//! USER32: windows, messages, painting and input.
//!
//! This is a host-side window manager in the spirit of the Win95 USER
//! module. Windows form a tree; each top-level window owns a backing surface
//! (in `GdiState::surfaces`) that GDI draws into and the host display
//! composites. Messages are delivered synchronously to guest window
//! procedures through [`GuestMemory::call_guest`], raw host input is routed
//! into the queue at retrieval time, and WM_PAINT/WM_TIMER are synthesised
//! from update regions and timers exactly when the queue is otherwise empty.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::gdi::{self, read_rect, sys_color, write_rect, DcTarget, SYSBRUSH_BASE},
    win32::gfx::{self, Rect, Region, Rgb, Surface, Target},
    win32::{
        caret,
        name_of, read_cstr, write_cstr, ApiContext, ApiOutcome, GuestClass, GuestHook, GuestMemory,
        GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SharedState,
    },
};

pub const DESKTOP_HWND: u32 = 0x0000_0010;

/// Mirrored windows' layout (#811).
pub mod rtl;
pub mod scrollinfo;
#[cfg(test)]
mod broadcast_tests;
#[cfg(test)]
mod sendmsg_tests;
#[cfg(test)]
mod threadend_tests;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod capture_tests;
#[cfg(test)]
mod movesize_tests;

// Window styles.
pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_MINIMIZE: u32 = 0x2000_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_DISABLED: u32 = 0x0800_0000;
pub const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub const WS_MAXIMIZE: u32 = 0x0100_0000;
pub const WS_CAPTION: u32 = 0x00C0_0000;
pub const WS_BORDER: u32 = 0x0080_0000;
pub const WS_DLGFRAME: u32 = 0x0040_0000;
pub const WS_VSCROLL: u32 = 0x0020_0000;
pub const WS_HSCROLL: u32 = 0x0010_0000;
pub const WS_SYSMENU: u32 = 0x0008_0000;
pub const WS_THICKFRAME: u32 = 0x0004_0000;
pub const WS_MINIMIZEBOX: u32 = 0x0002_0000;
pub const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
pub const WS_EX_DLGMODALFRAME: u32 = 0x0000_0001;
pub const WS_EX_NOPARENTNOTIFY: u32 = 0x0000_0004;
pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_APPWINDOW: u32 = 0x0004_0000;
pub const WS_EX_WINDOWEDGE: u32 = 0x0000_0100;
pub const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
pub const WS_EX_CONTEXTHELP: u32 = 0x0000_0400;
pub const WS_EX_STATICEDGE: u32 = 0x0002_0000;

// Messages.
pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_MOVE: u32 = 0x0003;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_ACTIVATE: u32 = 0x0006;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_ENABLE: u32 = 0x000A;
pub const WM_SETTEXT: u32 = 0x000C;
pub const WM_GETTEXT: u32 = 0x000D;
pub const WM_GETTEXTLENGTH: u32 = 0x000E;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUIT: u32 = 0x0012;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SHOWWINDOW: u32 = 0x0018;
pub const WM_ACTIVATEAPP: u32 = 0x001C;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_MOUSEACTIVATE: u32 = 0x0021;
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_SETFONT: u32 = 0x0030;
pub const WM_GETFONT: u32 = 0x0031;
pub const WM_WINDOWPOSCHANGING: u32 = 0x0046;
pub const WM_WINDOWPOSCHANGED: u32 = 0x0047;
pub const WM_CONTEXTMENU: u32 = 0x007B;
pub const WM_NCCREATE: u32 = 0x0081;
pub const WM_NCDESTROY: u32 = 0x0082;
pub const WM_NCCALCSIZE: u32 = 0x0083;
pub const WM_NCHITTEST: u32 = 0x0084;
pub const WM_NCPAINT: u32 = 0x0085;
pub const WM_NCACTIVATE: u32 = 0x0086;
pub const WM_GETDLGCODE: u32 = 0x0087;
pub const WM_NCMOUSEMOVE: u32 = 0x00A0;
pub const WM_NCLBUTTONDOWN: u32 = 0x00A1;
pub const WM_NCLBUTTONUP: u32 = 0x00A2;
pub const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
pub const WM_NCRBUTTONDOWN: u32 = 0x00A4;
pub const WM_NCRBUTTONUP: u32 = 0x00A5;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const SC_CLOSE: u32 = 0xF060;
/// A class whose windows have no Close command (no Alt+F4).
pub const CS_NOCLOSE: u32 = 0x0200;
pub const WM_SYSKEYUP: u32 = 0x0105;
pub const WM_SYSCHAR: u32 = 0x0106;
pub const WM_DEADCHAR: u32 = 0x0103;
pub const WM_SYSDEADCHAR: u32 = 0x0107;
pub const WM_INITDIALOG: u32 = 0x0110;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_SYSCOMMAND: u32 = 0x0112;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_HSCROLL: u32 = 0x0114;
pub const WM_VSCROLL: u32 = 0x0115;
pub const WM_INITMENU: u32 = 0x0116;
pub const WM_INITMENUPOPUP: u32 = 0x0117;
pub const WM_MENUSELECT: u32 = 0x011F;
pub const WM_ENTERIDLE: u32 = 0x0121;
pub const WM_CTLCOLORMSGBOX: u32 = 0x0132;
pub const WM_CTLCOLOREDIT: u32 = 0x0133;
pub const WM_CTLCOLORLISTBOX: u32 = 0x0134;
pub const WM_CTLCOLORBTN: u32 = 0x0135;
pub const WM_CTLCOLORDLG: u32 = 0x0136;
pub const WM_CTLCOLORSCROLLBAR: u32 = 0x0137;
pub const WM_CTLCOLORSTATIC: u32 = 0x0138;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_SIZING: u32 = 0x0214;
pub const WM_MOVING: u32 = 0x0216;
pub const WM_ENTERSIZEMOVE: u32 = 0x0231;
pub const WM_EXITSIZEMOVE: u32 = 0x0232;

/// Caps Lock (bit 0), Num Lock (1), Scroll Lock (2) on: the session's, as
/// the desktop follows the keyboards; GetKeyState's toggle bits for
/// VK_CAPITAL, VK_NUMLOCK and VK_SCROLL.
static LOCK_TOGGLES: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

pub fn set_lock_toggles(caps: bool, num: bool, scroll: bool) {
    LOCK_TOGGLES.store(caps as u8 | (num as u8) << 1 | (scroll as u8) << 2, core::sync::atomic::Ordering::Release);
}

/// A key's state as GetKeyState gives it: the lock keys' toggle bits are
/// the session's.
fn key_state(keys: &[u8], vk: usize) -> u8 {
    let state = keys.get(vk).copied().unwrap_or(0);
    let lock = match vk {
        0x14 => 0,
        0x90 => 1,
        0x91 => 2,
        _ => return state,
    };
    let on = LOCK_TOGGLES.load(core::sync::atomic::Ordering::Acquire) & 1 << lock != 0;
    (state & !1) | on as u8
}
const SPI_GETWHEELSCROLLLINES: u32 = 0x68;
const SPI_GETWHEELSCROLLCHARS: u32 = 0x6C;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
/// A wheel notch.
pub const WHEEL_DELTA: i32 = 120;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_MBUTTONDBLCLK: u32 = 0x0209;
pub const WM_PARENTNOTIFY: u32 = 0x0210;
pub const WM_ENTERMENULOOP: u32 = 0x0211;
pub const WM_EXITMENULOOP: u32 = 0x0212;
pub const WM_CAPTURECHANGED: u32 = 0x0215;

// Hit-test codes.
pub const HTERROR: i32 = -2;
pub const HTTRANSPARENT: i32 = -1;
pub const HTNOWHERE: i32 = 0;
pub const HTCLIENT: i32 = 1;
pub const HTCAPTION: i32 = 2;
pub const HTSYSMENU: i32 = 3;
/// The size box between the scroll bars (HTGROWBOX).
pub const HTSIZE: i32 = 4;
pub const HTMENU: i32 = 5;
pub const HTHSCROLL: i32 = 6;
pub const HTVSCROLL: i32 = 7;
pub const HTMINBUTTON: i32 = 8;
pub const HTMAXBUTTON: i32 = 9;
pub const HTLEFT: i32 = 10;
pub const HTRIGHT: i32 = 11;
pub const HTTOP: i32 = 12;
pub const HTTOPLEFT: i32 = 13;
pub const HTTOPRIGHT: i32 = 14;
pub const HTBOTTOM: i32 = 15;
pub const HTBOTTOMLEFT: i32 = 16;
pub const HTBOTTOMRIGHT: i32 = 17;
pub const HTBORDER: i32 = 18;
pub const HTCLOSE: i32 = 20;
pub const HTHELP: i32 = 21;

// The frame's sizes (#883, #896). Each is what GetSystemMetrics answers,
// what the frame draws, what AdjustWindowRect and WM_NCCALCSIZE take from
// the window and what WM_NCHITTEST goes by: one number for all four. The
// values are Windows' (Server 2022 and 2025, windows-oracle runs
// 50393678413 and 50521084241, kept in testdata/frame883-windows.txt and
// testdata/frame896-windows.txt).

/// A caption's height (SM_CYCAPTION); a tool window's is the same
/// (SM_CYSMCAPTION).
pub const CAPTION_HEIGHT: i32 = 23;
/// A menu bar's height, one row of it (SM_CYMENU).
pub const MENU_HEIGHT: i32 = 20;
/// A caption button's width and height (SM_CXSIZE, SM_CYSIZE): side by
/// side at the caption's end, from its top.
pub const CAPTION_BUTTON: (i32, i32) = (36, 22);
/// A tool window's caption button (SM_CXSMSIZE, SM_CYSMSIZE).
pub const SMALL_CAPTION_BUTTON: (i32, i32) = (22, 22);
/// A menu bar's buttons (SM_CXMENUSIZE, SM_CYMENUSIZE): a row of the bar
/// without its bottom line.
pub const MENU_BUTTON: i32 = MENU_HEIGHT - 1;
/// The default check mark's size (SM_CXMENUCHECK, SM_CYMENUCHECK,
/// GetMenuCheckMarkDimensions): a menu's rows leave that much before
/// their text.
pub const MENU_CHECK: i32 = 15;
/// A caption's icon and the width that opens the system menu: the small
/// icon (SM_CXSMICON) and 3 pixels beside it, 19 as on Windows.
pub const CAPTION_ICON: i32 = 16;
pub const CAPTION_ICON_WIDTH: i32 = CAPTION_ICON + 3;
/// A sizing frame (SM_CXSIZEFRAME) and a dialog frame (SM_CXFIXEDFRAME),
/// and the padding Windows adds to every captioned window's frame
/// (SM_CXPADDEDBORDER): a captioned window's frame is SIZE_FRAME +
/// PADDED_BORDER = 8, a sizing frame without a caption one less (#896).
/// Of such a frame one pixel shows, the one next to the client area; the
/// rest is an invisible sizing border (`shown_bounds`).
pub const SIZE_FRAME: i32 = 4;
pub const FIXED_FRAME: i32 = 3;
pub const PADDED_BORDER: i32 = 4;
/// The frame of a captioned window (SM_CXFRAME + SM_CXPADDEDBORDER).
pub const SYSTEM_FRAME: i32 = SIZE_FRAME + PADDED_BORDER;
/// A scroll bar's thickness and its arrow buttons' length (SM_CXVSCROLL,
/// SM_CYHSCROLL and the rest): 17 on Windows (#859; Server 2022 and 2025,
/// windows-oracle runs 50324295889 and 50333635996).
pub const SCROLL_SIZE: i32 = 17;
/// Height of the shell's taskbar along the bottom of the screen: the work
/// area (SPI_GETWORKAREA, GetMonitorInfo, maximized windows) ends above it.
pub const TASKBAR_HEIGHT: i32 = 28;

const CW_USEDEFAULT: i32 = i32::MIN;

pub fn lo(value: u32) -> i32 {
    value as u16 as i16 as i32
}

pub fn hi(value: u32) -> i32 {
    (value >> 16) as u16 as i16 as i32
}

/// TabbedTextOut's and GetTabbedTextExtent's tab stops: `count` of them
/// at `va`.
pub fn tab_stops(memory: &mut dyn GuestMemory, count: u32, va: u32) -> Vec<i32> {
    (0..count.min(64)).map(|i| memory.read_u32(va + i * 4).unwrap_or(0) as i32).collect()
}

/// How far apart the tab stops are when none are given: eight average
/// characters of the DC's font, the average being the dialog units'
/// (the 52 letters' width by 52, rounded), not tmAveCharWidth. Windows,
/// #890 (run 50469340782): DejaVu Sans 16 has a tmAveCharWidth of 8 and
/// letters 508 wide, and its tabs are 80 apart.
pub fn tab_default(ctx: &ApiContext, hdc: u32) -> i32 {
    let shared = ctx.shared.borrow();
    let font = shared.gdi.dcs.get(&hdc).map_or(0, |dc| dc.attrs.font);
    8 * crate::win32::controls::font_base_units(&shared, font).0
}

/// Where each tab-separated piece of a line goes, from the pieces'
/// widths and the tab stops (`tab_stops`), and the line's width.
/// TabbedTextOutA and W, GetTabbedTextExtentA and W share it.
///
/// As Windows places them (#890, run 50469340782, "AV", "AVATAR To" and
/// "office", 21, 81 and 42 wide, between tabs): a piece after a tab
/// starts at the first stop past the end of the one before. No stops:
/// every `default` pixels (`tab_default`: 80, 160; the line 282). One
/// stop: every that many (40: 202; a stop of 0 is one pixel). Several:
/// those, and past the last of them every `default` again (30 and 50:
/// 30, then 160). A negative stop is where a piece ends, the first one
/// that leaves it room: -90 puts "AVATAR To" from 99 to 180 and
/// "office" from 228 to 270; 70 and -200 put "office" from 158 to 200.
pub fn tab_offsets(widths: &[i32], tabs: &[i32], default: i32) -> (Vec<i32>, i32) {
    let default = default.max(1);
    let mut x = 0;
    let mut offsets = Vec::with_capacity(widths.len());
    for (index, &width) in widths.iter().enumerate() {
        if index > 0 {
            let every = (x / default + 1) * default;
            x = match tabs {
                [] => every,
                &[stop] if stop >= 0 => {
                    let step = stop.max(1);
                    (x / step + 1) * step
                }
                &[stop] => {
                    // The first multiple the piece ends at with room.
                    let step = -stop;
                    ((x + width + step - 1) / step).max(1) * step - width
                }
                stops => stops.iter().find_map(|&stop| if stop >= 0 { (stop > x).then_some(stop) } else { (-stop - width >= x).then_some(-stop - width) }).unwrap_or(every),
            };
        }
        offsets.push(x);
        x += width;
    }
    (offsets, x)
}

pub fn make_long(low: i32, high: i32) -> u32 {
    (low as u16 as u32) | ((high as u16 as u32) << 16)
}

// ── Geometry ──────────────────────────────────────────────────────────────

pub fn has_menu_bar(window: &GuestWindow) -> bool {
    window.menu != 0 && window.style & WS_CHILD == 0
}

/// Frame width for a style (#896, Windows Server 2022 and 2025, run
/// 50521084241): a caption's frame is SYSTEM_FRAME (8) whatever its other
/// bits, a tool window's and a dialog's too; a sizing frame without a
/// caption one less (7), but for WS_BORDER, WS_DLGFRAME or
/// WS_EX_DLGMODALFRAME with it (8); then a dialog frame (3) and a thin
/// border (1).
pub fn frame_width(style: u32, ex_style: u32) -> i32 {
    let dialog = style & WS_DLGFRAME != 0 || ex_style & WS_EX_DLGMODALFRAME != 0;
    if style & WS_CAPTION == WS_CAPTION {
        SYSTEM_FRAME
    } else if style & WS_THICKFRAME != 0 {
        SYSTEM_FRAME - 1 + (dialog || style & WS_BORDER != 0) as i32
    } else if dialog {
        FIXED_FRAME
    } else if style & WS_BORDER != 0 {
        1
    } else {
        0
    }
}

/// Whether a style's frame is the wide one Windows' DWM draws: a caption
/// or a sizing frame (7 or 8, one pixel of it shown).
pub fn wide_frame(style: u32) -> bool {
    style & WS_CAPTION == WS_CAPTION || style & WS_THICKFRAME != 0
}

/// The edges inside the frame: WS_EX_CLIENTEDGE's 2 and
/// WS_EX_STATICEDGE's 1 (3 with both); a wide frame takes in a static
/// edge (a WS_OVERLAPPEDWINDOW with it has its client area at 8,31).
pub fn edge_width(style: u32, ex_style: u32) -> i32 {
    let client = if ex_style & WS_EX_CLIENTEDGE != 0 { 2 } else { 0 };
    let fixed = ex_style & WS_EX_STATICEDGE != 0 && !wide_frame(style);
    client + fixed as i32
}

/// The part of a window that shows on the screen, in window coordinates
/// (#896): a top-level window with a wide frame (`wide_frame`) shows its
/// frame's top and, at the left, right and bottom, the one pixel next to
/// the client area's edge (DWMWA_EXTENDED_FRAME_BOUNDS: 7 0 193 93 of a
/// WS_OVERLAPPEDWINDOW 200 x 100, 6 0 194 94 of a WS_POPUP |
/// WS_THICKFRAME, 9 0 191 91 with WS_EX_CLIENTEDGE); the rest of the
/// frame is an invisible sizing border, the desktop or the windows behind
/// showing there. Maximized, none of its frame shows (0 0 1024 720 of a
/// window at -8 -8 1032 728: the work area). A child and any other frame
/// show all of the window. A window that drew its own frame
/// (WM_NCCALCSIZE) shows to a pixel outside its client area where that
/// is in the frame.
pub fn shown_bounds(window: &GuestWindow) -> Rect {
    let whole = Rect::sized(0, 0, window.width, window.height);
    if window.style & WS_CHILD != 0 || window.minimized || !wide_frame(window.style) {
        return whole;
    }
    // (A client edge is in the frame's hidden part; a static edge shows,
    // inside the pixel that shows of the frame: 6 0 194 94 of a
    // WS_OVERLAPPEDWINDOW with WS_EX_STATICEDGE, whose client area is
    // still at 8,31.)
    let static_edge = window.ex_style & (WS_EX_STATICEDGE | WS_EX_CLIENTEDGE) == WS_EX_STATICEDGE;
    let frame = frame_width(window.style, window.ex_style) + edge_width(window.style, window.ex_style) - static_edge as i32;
    let (left, top, right, bottom) = match window.nc_override {
        Some((l, t, r, b)) => (l.min(frame), t.min(frame), r.min(frame), b.min(frame)),
        None => (frame, frame, frame, frame),
    };
    if window.maximized {
        return Rect::new(left, top, window.width - right, window.height - bottom).intersect(&whole);
    }
    let hidden = |inset: i32| (inset - 1).max(0);
    Rect::new(hidden(left), 0, window.width - hidden(right), window.height - hidden(bottom)).intersect(&whole)
}

/// Non-client insets (left, top, right, bottom) of a window.
pub fn nc_insets(window: &GuestWindow) -> (i32, i32, i32, i32) {
    if let Some(insets) = window.nc_override {
        return insets;
    }
    standard_insets(window)
}

/// The standard frame's insets of a window: its styles', and the rows of
/// its menu bar beyond the first, 19 each (#897: a bar of three rows
/// under a caption that ends at 31 puts the client area at 89; Windows
/// Server 2022 and 2025, run 50468784227). AdjustWindowRectEx knows of
/// one row only, there as here.
pub fn standard_insets(window: &GuestWindow) -> (i32, i32, i32, i32) {
    window_fit(window).insets
}

/// What of a window's standard frame its size leaves room for
/// (`nc_fit`).
pub fn window_fit(window: &GuestWindow) -> NcFit {
    let rows = if has_menu_bar(window) { window.menu_rows * MENU_BUTTON } else { 0 };
    let mut fit = nc_fit(scroll_style(window), window.ex_style, has_menu_bar(window), rows, window.width, window.height);
    // A control's own part inside (a toolbar's divider, #1027).
    fit.insets.1 += window.nc_extra_top;
    fit
}

/// A window's frame as DefWindowProc's WM_NCCALCSIZE fits it to a window
/// `width` x `height` (#1018): the insets, and whether the client edge
/// and the scroll bars are there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NcFit {
    pub insets: (i32, i32, i32, i32),
    pub client_edge: bool,
    pub vscroll: bool,
    pub hscroll: bool,
}

/// The standard frame of a window `width` x `height` (`style` as far as
/// its own scroll bars go, `extra_rows` its menu bar's rows beyond the
/// first). Windows Server 2025 and 2022 (#1018;
/// `scripts/windows-oracle/nc1018.c`, runs 50516106991 and 50516485587,
/// kept as `testdata/nc1018-windows.txt`): the frame, caption, menu bar
/// and a static edge are always taken, the client area then empty (and
/// at their inside corner) when they do not fit; the client edge only
/// when the rest is 4 x 4 or more, and else not at all (a
/// WS_EX_CLIENTEDGE window 2 or 3 wide is all client area); the vertical
/// scroll bar only when the rest is at least 17 wide, the horizontal one
/// only when it is more than 17 high, both judged before either is taken
/// and neither when the frame leaves nothing (a WS_EX_CLIENTEDGE |
/// WS_VSCROLL window 100 x 4 has its bar, 79 x 0 left).
pub fn nc_fit(style: u32, ex_style: u32, menu: bool, extra_rows: i32, width: i32, height: i32) -> NcFit {
    let frame = frame_width(style, ex_style);
    let mut insets = (frame, frame, frame, frame);
    if style & WS_CAPTION == WS_CAPTION {
        insets.1 += CAPTION_HEIGHT;
    }
    if menu {
        insets.1 += MENU_HEIGHT + extra_rows;
    }
    let client_edge_style = ex_style & WS_EX_CLIENTEDGE != 0;
    // (A static edge beside a client edge too, 3 in all, but not inside
    // a wide frame, which takes it in: `edge_width`, #896.)
    if ex_style & WS_EX_STATICEDGE != 0 && !wide_frame(style) {
        insets = (insets.0 + 1, insets.1 + 1, insets.2 + 1, insets.3 + 1);
    }
    let rest = |insets: (i32, i32, i32, i32)| ((width - insets.0 - insets.2).max(0), (height - insets.1 - insets.3).max(0));
    let (framed_w, framed_h) = rest(insets);
    let client_edge = client_edge_style && framed_w >= 4 && framed_h >= 4;
    if client_edge {
        insets = (insets.0 + 2, insets.1 + 2, insets.2 + 2, insets.3 + 2);
    }
    let (w, h) = rest(insets);
    let vscroll = style & WS_VSCROLL != 0 && w >= SCROLL_SIZE && framed_h > 0;
    let hscroll = style & WS_HSCROLL != 0 && h > SCROLL_SIZE && framed_w > 0;
    if vscroll {
        // (At the left of a mirrored window, #811, or one with
        // WS_EX_LEFTSCROLLBAR, #1038.)
        if rtl::scroll_bar_left(ex_style) {
            insets.0 += SCROLL_SIZE;
        } else {
            insets.2 += SCROLL_SIZE;
        }
    }
    if hscroll {
        insets.3 += SCROLL_SIZE;
    }
    NcFit { insets, client_edge, vscroll, hscroll }
}

/// The scroll bar styles of `style` a window has room for (`nc_fit`); a
/// window that chose its own frame keeps them all.
pub fn fitted_bars(window: &GuestWindow, style: u32) -> u32 {
    if window.nc_override.is_some() {
        return style;
    }
    let fit = window_fit(window);
    let mut style = style;
    if !fit.vscroll {
        style &= !WS_VSCROLL;
    }
    if !fit.hscroll {
        style &= !WS_HSCROLL;
    }
    style
}

/// Ask a 64-bit program's window for its client area (WM_NCCALCSIZE with
/// the window rectangle): a program may claim the caption for itself.
/// The standard frame is what DefWindowProc gives.
pub fn calc_nc_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if !ctx.shared.borrow().x64 {
        return;
    }
    let Some((width, height, style)) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height, w.style)) else {
        return;
    };
    if style & WS_CHILD != 0 {
        return;
    }
    // NCCALCSIZE_PARAMS: three RECTs and a WINDOWPOS pointer, then the
    // WINDOWPOS (hwnd, insert after, x, y, cx, cy, flags).
    let params = scratch(ctx, 128);
    let pos = params + 56;
    let mut bytes = Vec::new();
    for _ in 0..3 {
        for value in [0, 0, width, height] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&(pos as u64).to_le_bytes());
    bytes.extend_from_slice(&(hwnd as u64).to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    for value in [0, 0, width, height, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.resize(128, 0);
    let _ = memory.write_bytes(params, &bytes);
    send(ctx, memory, hwnd, WM_NCCALCSIZE, 1, params);
    let rect: Vec<i32> = memory
        .read_bytes(params, 16)
        .unwrap_or_default()
        .chunks_exact(4)
        .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    free_scratch(ctx, params);
    if rect.len() != 4 {
        return;
    }
    let insets = (rect[0], rect[1], width - rect[2], height - rect[3]);
    let mut shared = ctx.shared.borrow_mut();
    if let Some(window) = shared.gui.window_mut(hwnd) {
        let standard = standard_insets(window);
        let chosen = (insets != standard).then_some(insets);
        if window.nc_override != chosen {
            window.nc_override = chosen;
            window.nc_dirty = true;
        }
    }
}

/// A window's style as far as its own scroll bars go: a combo box passes
/// WS_VSCROLL/WS_HSCROLL on to its drop-down list and shows none itself.
fn scroll_style(window: &GuestWindow) -> u32 {
    if crate::win32::controls::is_combo_window(window) {
        window.style & !(WS_VSCROLL | WS_HSCROLL)
    } else {
        window.style
    }
}

pub fn nc_insets_for(style: u32, ex_style: u32, menu: bool) -> (i32, i32, i32, i32) {
    let frame = frame_width(style, ex_style);
    let mut insets = (frame, frame, frame, frame);
    if style & WS_CAPTION == WS_CAPTION {
        insets.1 += CAPTION_HEIGHT;
    }
    if menu {
        insets.1 += MENU_HEIGHT;
    }
    let edge = edge_width(style, ex_style);
    insets.0 += edge;
    insets.1 += edge;
    insets.2 += edge;
    insets.3 += edge;
    if style & WS_VSCROLL != 0 {
        // (At the left of a mirrored window, #811, or one with
        // WS_EX_LEFTSCROLLBAR, #1038.)
        if rtl::scroll_bar_left(ex_style) {
            insets.0 += SCROLL_SIZE;
        } else {
            insets.2 += SCROLL_SIZE;
        }
    }
    if style & WS_HSCROLL != 0 {
        insets.3 += SCROLL_SIZE;
    }
    insets
}

/// Client rectangle size of a window.
pub fn client_size(window: &GuestWindow) -> (i32, i32) {
    let (l, t, r, b) = nc_insets(window);
    (
        (window.width - l - r).max(0),
        (window.height - t - b).max(0),
    )
}

/// Position of a window's top-left corner inside its top-level window, and
/// that top-level window's handle.
pub fn origin_in_top(gui: &GuiState, hwnd: u32) -> Option<(u32, i32, i32)> {
    let window = gui.window(hwnd)?;
    if window.parent == 0 || window.style & WS_CHILD == 0 {
        return Some((hwnd, 0, 0));
    }
    let parent = gui.window(window.parent)?;
    let (top, px, py) = origin_in_top(gui, window.parent)?;
    let (l, t, _, _) = nc_insets(parent);
    // (In a mirrored parent x is measured from its right edge, #811.)
    Some((top, px + l + rtl::child_left(parent, window), py + t + window.y))
}

/// Screen position of a window's top-left corner.
pub fn window_screen_origin(gui: &GuiState, hwnd: u32) -> (i32, i32) {
    match origin_in_top(gui, hwnd) {
        Some((top, x, y)) => {
            let top = gui.window(top);
            (
                top.map(|w| w.x).unwrap_or(0) + x,
                top.map(|w| w.y).unwrap_or(0) + y,
            )
        }
        None => (0, 0),
    }
}

/// Where a window's client area starts as WM_MOVE says it: in its
/// parent's client area (the screen for a top-level window), in device
/// (left to right) units.
pub fn client_move_point(gui: &GuiState, hwnd: u32) -> Option<(i32, i32)> {
    let window = gui.window(hwnd)?;
    let (l, t, _, _) = nc_insets(window);
    Some((rtl::device_left(gui, window) + l, window.y + t))
}

/// Screen position of a window's client origin.
pub fn client_screen_origin(gui: &GuiState, hwnd: u32) -> (i32, i32) {
    if hwnd == 0 || hwnd == DESKTOP_HWND {
        return (0, 0);
    }
    let (x, y) = window_screen_origin(gui, hwnd);
    let (l, t, _, _) = gui.window(hwnd).map(nc_insets).unwrap_or((0, 0, 0, 0));
    (x + l, y + t)
}

pub fn window_screen_rect(gui: &GuiState, hwnd: u32) -> Rect {
    if hwnd == DESKTOP_HWND || hwnd == 0 {
        return Rect::new(0, 0, gui.screen.0, gui.screen.1);
    }
    let (x, y) = window_screen_origin(gui, hwnd);
    let (w, h) = gui
        .window(hwnd)
        .map(|w| (w.width, w.height))
        .unwrap_or((0, 0));
    Rect::sized(x, y, w, h)
}

/// A window and all its ancestors are visible.
pub fn is_visible_chain(gui: &GuiState, hwnd: u32) -> bool {
    let mut current = hwnd;
    for _ in 0..32 {
        let Some(window) = gui.window(current) else {
            return false;
        };
        if !window.visible || window.minimized {
            return false;
        }
        if window.parent == 0 || window.style & WS_CHILD == 0 {
            return true;
        }
        current = window.parent;
    }
    false
}

/// Children of `parent` in z-order from bottom to top.
pub fn children(gui: &GuiState, parent: u32) -> Vec<u32> {
    gui.windows
        .iter()
        .filter(|w| w.parent == parent && w.style & WS_CHILD != 0)
        .map(|w| w.hwnd)
        .collect()
}

/// The width of a DC on `hwnd`: its client area's, or with `client`
/// false its whole window's. A mirrored DC (WS_EX_LAYOUTRTL) is mirrored
/// in it.
pub fn dc_width(gui: &GuiState, hwnd: u32, client: bool) -> Option<i32> {
    let window = gui.window(hwnd)?;
    if !client {
        return Some(window.width);
    }
    let (l, _, r, _) = nc_insets(window);
    Some((window.width - l - r).max(0))
}

/// Geometry of a DC on `hwnd`: top-level window, device origin inside its
/// surface and the visible clip region in surface coordinates.
pub fn dc_geometry(gui: &GuiState, hwnd: u32, client: bool) -> Option<(u32, i32, i32, Region)> {
    let window = gui.window(hwnd)?;
    let (top, wx, wy) = origin_in_top(gui, hwnd)?;
    let (l, t, r, b) = nc_insets(window);
    let area = if client {
        Rect::new(
            wx + l,
            wy + t,
            wx + window.width - r,
            wy + window.height - b,
        )
    } else {
        Rect::sized(wx, wy, window.width, window.height)
    };
    let (ox, oy) = (area.left, area.top);
    if !is_visible_chain(gui, hwnd) {
        return Some((top, ox, oy, Region::empty()));
    }
    let mut clip = Region::from_rect(area);
    // A window region (SetWindowRgn) clips the window's drawing, and its
    // children's.
    let shaped = |clip: Region, window: &GuestWindow, x: i32, y: i32| match &window.region {
        Some(region) => {
            let mut region = region.clone();
            region.offset(x, y);
            clip.intersect(&region)
        }
        None => clip,
    };
    clip = shaped(clip, window, wx, wy);
    // Clip to every ancestor's client area.
    let mut current = window;
    while current.parent != 0 && current.style & WS_CHILD != 0 {
        let Some(parent) = gui.window(current.parent) else {
            break;
        };
        let (_, px, py) = origin_in_top(gui, parent.hwnd)?;
        let (pl, pt, pr, pb) = nc_insets(parent);
        clip = clip.intersect_rect(&Rect::new(
            px + pl,
            py + pt,
            px + parent.width - pr,
            py + parent.height - pb,
        ));
        clip = shaped(clip, parent, px, py);
        // Ancestors with WS_CLIPSIBLINGS also hide siblings above them
        // (as Windows' visible region of a child is inside its parent's):
        // a file dialog's template, below its standard controls, does not
        // paint over them with its own controls (#740).
        if parent.style & WS_CHILD != 0 && parent.style & WS_CLIPSIBLINGS != 0 {
            clip = without_siblings_above(gui, parent, clip)?;
        }
        current = parent;
    }
    if client && window.style & WS_CLIPCHILDREN != 0 {
        for child in children(gui, hwnd) {
            let Some(child_window) = gui.window(child) else {
                continue;
            };
            if !child_window.visible {
                continue;
            }
            let (_, cx, cy) = origin_in_top(gui, child)?;
            clip = clip.subtract_rect(&Rect::sized(
                cx,
                cy,
                child_window.width,
                child_window.height,
            ));
        }
    }
    if window.style & WS_CHILD != 0 && window.style & WS_CLIPSIBLINGS != 0 {
        clip = without_siblings_above(gui, window, clip)?;
    }
    Some((top, ox, oy, clip))
}

/// `clip` less the visible siblings above `window` (WS_CLIPSIBLINGS).
fn without_siblings_above(gui: &GuiState, window: &GuestWindow, mut clip: Region) -> Option<Region> {
    let siblings = children(gui, window.parent);
    let position = siblings.iter().position(|s| *s == window.hwnd).unwrap_or(0);
    for sibling in &siblings[position + 1..] {
        let Some(sibling_window) = gui.window(*sibling) else {
            continue;
        };
        if !sibling_window.visible {
            continue;
        }
        let (_, sx, sy) = origin_in_top(gui, *sibling)?;
        clip = clip.subtract_rect(&Rect::sized(sx, sy, sibling_window.width, sibling_window.height));
    }
    Some(clip)
}

/// Deepest visible child of `hwnd` under the screen point, or `hwnd`.
pub fn child_at(gui: &GuiState, hwnd: u32, sx: i32, sy: i32) -> u32 {
    let mut current = hwnd;
    'outer: for _ in 0..32 {
        let (cx, cy) = client_screen_origin(gui, current);
        let Some(window) = gui.window(current) else {
            return current;
        };
        let (cw, ch) = client_size(window);
        if !Rect::sized(cx, cy, cw, ch).contains(sx, sy) {
            return current;
        }
        for child in children(gui, current).into_iter().rev() {
            let Some(child_window) = gui.window(child) else {
                continue;
            };
            if !child_window.visible {
                continue;
            }
            let rect = Rect::sized(
                cx + rtl::child_left(window, child_window),
                cy + child_window.y,
                child_window.width,
                child_window.height,
            );
            if rect.contains(sx, sy) && in_window_region(child_window, sx - rect.left, sy - rect.top) {
                current = child;
                continue 'outer;
            }
        }
        return current;
    }
    current
}

/// The windows a program shows on the taskbar, in its order: visible
/// top-level windows with a title (minimized ones too), by Windows' rule:
/// not owned by another window and not a tool window, unless
/// WS_EX_APPWINDOW asks for a button. A process with no such window has
/// none (the waiting half of an installer that re-ran itself elevated).
pub fn taskbar_windows(gui: &GuiState) -> impl Iterator<Item = &GuestWindow> {
    gui.windows.iter().filter(|w| {
        let own_button = w.ex_style & WS_EX_APPWINDOW != 0 || (w.owner == 0 && w.ex_style & WS_EX_TOOLWINDOW == 0);
        w.visible && w.parent == 0 && w.style & WS_CHILD == 0 && !w.title.is_empty() && own_button
    })
}

/// The user clicked a window's taskbar button: the program's own thread
/// brings it back if minimized and activates it (`fetch_message`).
pub fn activate_from_taskbar(gui: &mut GuiState, hwnd: u32) {
    if gui.window(hwnd).is_some() {
        gui.pending_activate = Some(hwnd);
        gui.pending_restore = true;
        gui.mark_dirty();
    }
}

/// A dialog of the shell's over the program closed: the window that was
/// in use is activated again, as Windows activates the window under a
/// closing one (#654). Only a window that is not minimized: Windows never
/// brings a minimized window back by activating it (#698). Whether it is
/// to be activated.
pub fn activate_again(gui: &mut GuiState, hwnd: u32) -> bool {
    if gui.window(hwnd).is_none_or(|w| w.minimized || !w.visible) {
        return false;
    }
    gui.pending_activate = Some(hwnd);
    gui.pending_restore = false;
    gui.mark_dirty();
    true
}

/// Topmost visible top-level window under a screen point (inside its
/// window region, if it has one; not where a layered window lets the
/// mouse through, #337).
pub fn top_level_at(gui: &GuiState, sx: i32, sy: i32) -> Option<u32> {
    gui.windows
        .iter()
        .rev()
        .filter(|w| (w.parent == 0 || w.style & WS_CHILD == 0) && w.visible && !w.minimized)
        .find(|w| Rect::sized(w.x, w.y, w.width, w.height).contains(sx, sy) && in_window_region(w, sx - w.x, sy - w.y) && !crate::win32::see_through::lets_mouse_through(w, sx - w.x, sy - w.y))
        .map(|w| w.hwnd)
}

/// Whether (x, y), relative to the window's top-left corner, is inside its
/// window region (`SetWindowRgn`): anywhere when it has none.
pub fn in_window_region(window: &GuestWindow, x: i32, y: i32) -> bool {
    window.region.as_ref().is_none_or(|region| region.contains(x, y))
}

/// Where a top-level window shows on the screen, `width` by `height`
/// (its surface's size) at its position, less what its window region
/// and its frame's invisible sizing border (`shown_bounds`, #896) leave
/// out: screen rectangles, banded as Windows keeps regions. The
/// compositor copies the window's surface only there, and the desktop
/// shows elsewhere.
pub fn shown_rects(window: &GuestWindow, width: i32, height: i32) -> Vec<Rect> {
    let mut rects = match shown_shape(window, width, height) {
        None => {
            let bounds = Rect::sized(0, 0, width, height);
            if bounds.is_empty() { Vec::new() } else { vec![bounds] }
        }
        Some(region) => region.banded(),
    };
    for rect in &mut rects {
        *rect = rect.offset(window.x, window.y);
    }
    rects
}

/// The part of a top-level window's surface (`width` by `height`) that
/// shows, in its coordinates: inside its window region (SetWindowRgn) and
/// its frame's shown bounds (`shown_bounds`). None: all of it.
pub fn shown_shape(window: &GuestWindow, width: i32, height: i32) -> Option<Region> {
    let bounds = Rect::sized(0, 0, width, height);
    let shown = shown_bounds(window);
    let framed = shown != Rect::sized(0, 0, window.width, window.height);
    match &window.region {
        None if !framed => None,
        None => Some(Region::from_rect(shown.intersect(&bounds))),
        Some(region) if !framed => Some(region.intersect_rect(&bounds)),
        Some(region) => Some(region.intersect_rect(&shown.intersect(&bounds))),
    }
}

/// Rectangles of the caption buttons in window coordinates:
/// (close, maximize, minimize). A mirrored window's are at its left, the
/// close button leftmost (#811).
pub fn caption_buttons(window: &GuestWindow) -> (Option<Rect>, Option<Rect>, Option<Rect>) {
    let (close, max, min) = caption_buttons_ltr(window);
    let flip = |rect: Option<Rect>| rect.map(|r| rtl::window_rect_flip(window, r));
    (flip(close), flip(max), flip(min))
}

/// [`caption_buttons`] as a window laid out left to right has them.
///
/// Where Windows' hit test finds them (#883, #896: WM_NCHITTEST of
/// windows-oracle runs 50393678413 and 50521084241), from the frame's
/// inner edge at the top, SM_CYSIZE high: the close button SM_CXSIZE - 1
/// wide (35) at the frame's right, then the maximize button and, 2
/// pixels apart, the minimize button, SM_CXSIZE - 3 (33) each; a tool
/// window's close button SM_CXSMSIZE - 1 (21).
fn caption_buttons_ltr(window: &GuestWindow) -> (Option<Rect>, Option<Rect>, Option<Rect>) {
    if window.style & WS_CAPTION != WS_CAPTION || window.style & WS_SYSMENU == 0 {
        return (None, None, None);
    }
    let frame = frame_width(window.style, window.ex_style);
    let tool = window.ex_style & WS_EX_TOOLWINDOW != 0;
    let (bw, bh) = if tool { SMALL_CAPTION_BUTTON } else { CAPTION_BUTTON };
    let top = frame;
    let close = Rect::new(window.width - frame - (bw - 1), top, window.width - frame, top + bh);
    if tool || window.style & (WS_MAXIMIZEBOX | WS_MINIMIZEBOX) == 0 {
        return (Some(close), None, None);
    }
    let max = Rect::new(close.left - (bw - 3), top, close.left, top + bh);
    let min = Rect::new(max.left - 2 - (bw - 3), top, max.left - 2, top + bh);
    (Some(close), Some(max), Some(min))
}

/// The help button (WS_EX_CONTEXTHELP) of a captioned window with a
/// system menu and neither box: beside the close button, SM_CXSIZE - 2
/// (34) wide (#896). A mirrored window's at its left.
pub fn help_button(window: &GuestWindow) -> Option<Rect> {
    if window.ex_style & (WS_EX_CONTEXTHELP | WS_EX_TOOLWINDOW) != WS_EX_CONTEXTHELP || window.style & (WS_MAXIMIZEBOX | WS_MINIMIZEBOX) != 0 {
        return None;
    }
    let (close, _, _) = caption_buttons_ltr(window);
    let close = close?;
    let help = Rect::new(close.left - (CAPTION_BUTTON.0 - 2), close.top, close.left, close.bottom);
    Some(rtl::window_rect_flip(window, help))
}

/// Whether a window's caption shows its icon (the system menu's): a
/// captioned window with a system menu, not a tool window, and a dialog
/// frame's (WS_EX_DLGMODALFRAME) only when it was given an icon of its
/// own (#896: a dialog made from a DS_MODALFRAME template has none).
pub fn shows_caption_icon(window: &GuestWindow) -> bool {
    window.style & WS_CAPTION == WS_CAPTION
        && window.style & WS_SYSMENU != 0
        && window.ex_style & WS_EX_TOOLWINDOW == 0
        && (window.ex_style & WS_EX_DLGMODALFRAME == 0 || window.icon_small != 0 || window.icon_big != 0)
}

/// How far Windows' sizing corners reach (#896, run 50521084241): along
/// a captioned window's top 19 from the left and 18 from the right, along
/// its bottom 18 and 17; a tool window's top 15 and 14. A frame without
/// a caption's: the frame and SM_CYSIZE (29 of a frame of 7) each way.
const CORNER_TOP: (i32, i32) = (19, 18);
const CORNER_BOTTOM: (i32, i32) = (18, 17);
const TOOL_CORNER_TOP: (i32, i32) = (15, 14);

/// Default non-client hit test in window coordinates.
///
/// As Windows' DefWindowProc answers WM_NCHITTEST (#883, #896: every
/// pixel of 37 kinds of frame, windows-oracle run 50521084241, kept in
/// testdata/frame896-windows.txt): a captioned window's frame is 8 and
/// all of it sizes, the invisible part too; a caption's sizing band is
/// wider where nothing is in the caption (19 at the left, 18 at the
/// right) and a tool window's narrower (3); the caption of a window that
/// does not size takes its frame's top and sides, and the bottom of such
/// a frame is the client's but for its outer pixels; a maximized
/// window's caption takes its frame there too.
pub fn nc_hit_test(window: &GuestWindow, x: i32, y: i32) -> i32 {
    if x < 0 || y < 0 || x >= window.width || y >= window.height {
        return HTNOWHERE;
    }
    if let Some((l, t, r, b)) = window.nc_override {
        // The program drew its own frame: outside its client area is
        // border, or caption above it.
        if x >= l && y >= t && x < window.width - r && y < window.height - b {
            return HTCLIENT;
        }
        return if y < t && x >= l && x < window.width - r { HTCAPTION } else { HTBORDER };
    }
    let (w, h) = (window.width, window.height);
    let frame = frame_width(window.style, window.ex_style);
    let sized = window.style & WS_THICKFRAME != 0;
    let tool = window.ex_style & WS_EX_TOOLWINDOW != 0;
    let child = window.style & WS_CHILD != 0;
    if window.style & WS_CAPTION != WS_CAPTION {
        if sized {
            let corner = frame + CAPTION_BUTTON.1;
            if let Some(hit) = crate::win32::cursor::frame_hit(Rect::sized(0, 0, w, h), x, y, frame, corner) {
                return hit;
            }
        }
        return inner_hit(window, x, y);
    }
    let bottom = frame + CAPTION_HEIGHT;
    if y < bottom {
        return caption_hit(window, x, y, frame, sized && !window.maximized);
    }
    if sized {
        // The sides, and the bottom with its corners (a top-level
        // window's first row of it sizes sideways at its very ends).
        if y < h - frame {
            if x < frame {
                return HTLEFT;
            }
            if x >= w - frame {
                return HTRIGHT;
            }
            return inner_hit(window, x, y);
        }
        if y == h - frame && !child {
            if x <= frame {
                return HTLEFT;
            }
            if x >= w - frame {
                return HTRIGHT;
            }
        }
        return if x < CORNER_BOTTOM.0 {
            HTBOTTOMLEFT
        } else if x >= w - CORNER_BOTTOM.1 {
            HTBOTTOMRIGHT
        } else {
            HTBOTTOM
        };
    }
    // A frame that does not size: its outer pixels are border; the rest
    // of its bottom (and a tool window's sides) the client's.
    let (outer_left, outer_right) = (FIXED_FRAME, FIXED_FRAME - 1);
    if window.maximized {
        if y > h - frame && x >= frame && x < w - frame {
            return HTCLIENT;
        }
        if y >= h - frame || x < frame || x >= w - frame {
            return HTBORDER;
        }
        return inner_hit(window, x, y);
    }
    if y >= h - outer_right || x < outer_left || x >= w - outer_right {
        return HTBORDER;
    }
    let in_bands = x < frame || x >= w - frame;
    if y >= h - frame {
        return HTCLIENT;
    }
    if in_bands {
        // (A top-level tool window's first row under its caption is
        // border to its frame, as any other's.)
        return if tool && (child || y > bottom) { HTCLIENT } else { HTBORDER };
    }
    inner_hit(window, x, y)
}

/// [`nc_hit_test`] in a caption's rows (`frame` to the caption's bottom,
/// and the frame above it); `sizing`: its bands size the window.
fn caption_hit(window: &GuestWindow, x: i32, y: i32, frame: i32, sizing: bool) -> i32 {
    let w = window.width;
    let tool = window.ex_style & WS_EX_TOOLWINDOW != 0;
    let item = || {
        let (close, max, min) = caption_buttons(window);
        for (rect, hit) in [(close, HTCLOSE), (max, HTMAXBUTTON), (min, HTMINBUTTON), (help_button(window), HTHELP)] {
            if rect.is_some_and(|r| r.contains(x, y)) {
                return Some(hit);
            }
        }
        // The icon: SM_CXSMICON and 3 beside it, as high as the buttons
        // (at a mirrored window's right, #811).
        let near = if rtl::mirrored(window) { w - 1 - x } else { x };
        (shows_caption_icon(window) && near >= frame && near < frame + CAPTION_ICON_WIDTH && y >= frame && y < frame + CAPTION_BUTTON.1).then_some(HTSYSMENU)
    };
    if !sizing {
        return item().unwrap_or(HTCAPTION);
    }
    if tool {
        // A band of 3 round its caption, the corners rounded off at the
        // top, sizing corners to 17 down.
        if y < 3 {
            return if x < TOOL_CORNER_TOP.0 {
                HTTOPLEFT
            } else if x >= w - TOOL_CORNER_TOP.1 {
                HTTOPRIGHT
            } else {
                HTTOP
            };
        }
        let side = match y {
            3 => 5,
            4 => 4,
            _ => 3,
        };
        let corner = y < 17;
        if x < side {
            return if corner { HTTOPLEFT } else { HTLEFT };
        }
        if x >= w - side {
            return if corner { HTTOPRIGHT } else { HTRIGHT };
        }
        return if y < frame { HTCAPTION } else { item().unwrap_or(HTCAPTION) };
    }
    if y < frame {
        return if x < CORNER_TOP.0 {
            HTTOPLEFT
        } else if x >= w - CORNER_TOP.1 {
            HTTOPRIGHT
        } else {
            HTTOP
        };
    }
    // The frame's sides; then what is in the caption; then the wider
    // band where nothing is. The frame's first row inside is still top.
    let corner = y == frame;
    let (left, right) = if corner { (HTTOPLEFT, HTTOPRIGHT) } else { (HTLEFT, HTRIGHT) };
    if x < frame {
        return left;
    }
    if x >= w - frame {
        return right;
    }
    if let Some(hit) = item() {
        return hit;
    }
    if x < CORNER_TOP.0 {
        return left;
    }
    if x >= w - CORNER_TOP.1 {
        return right;
    }
    if corner {
        HTTOP
    } else {
        HTCAPTION
    }
}

/// [`nc_hit_test`] inside the frame: the menu bar, the scroll bars and
/// their corner, the client area, and the edges (border).
fn inner_hit(window: &GuestWindow, x: i32, y: i32) -> i32 {
    let frame = frame_width(window.style, window.ex_style);
    let mut top = frame;
    if window.style & WS_CAPTION == WS_CAPTION {
        top += CAPTION_HEIGHT;
    }
    // (All its rows and the line under them, between the frames, where
    // there is no item too, #897.)
    if has_menu_bar(window) && y >= top && y < top + MENU_HEIGHT + window.menu_rows * MENU_BUTTON && x >= frame && x < window.width - frame {
        return HTMENU;
    }
    let (l, t, r, b) = nc_insets(window);
    let (vertical, horizontal, corner) = rtl::scroll_bar_rects(window, scroll_style(window));
    if vertical.is_some_and(|rect| rect.contains(x, y)) {
        return HTVSCROLL;
    }
    if horizontal.is_some_and(|rect| rect.contains(x, y)) {
        return HTHSCROLL;
    }
    // (The box between the bars sizes a window that sizes, #896.)
    // (Else it is HTSIZE, which sizes nothing: Windows' answer there in
    // a child without a sizing frame, nc1038.c, #1038.)
    if corner.is_some_and(|rect| rect.contains(x, y)) {
        if window.style & WS_THICKFRAME != 0 && !window.maximized {
            return if rtl::scroll_bar_left(window.ex_style) { HTBOTTOMLEFT } else { HTBOTTOMRIGHT };
        }
        return HTSIZE;
    }
    if x >= l && y >= t && x < window.width - r && y < window.height - b {
        return HTCLIENT;
    }
    HTBORDER
}

// ── Painting helpers ─────────────────────────────────────────────────────

/// Draw directly into the area of a window (bypassing guest DCs). Used for
/// non-client frames, menus and the built-in controls.
///
/// `mirror`: the client width of a mirrored (WS_EX_LAYOUTRTL) window
/// whose client area is painted (#821). The painter then draws as a
/// mirrored DC does: a rectangle at the mirror image of its pixels, and
/// a run of text left to right at the mirror image of where it would be
/// (as DrawText puts it), so a control that lays itself out from x = 0
/// is drawn from its right edge.
pub struct Painter<'a> {
    pub surface: &'a mut Surface,
    pub clip: Region,
    pub ox: i32,
    pub oy: i32,
    pub mirror: Option<i32>,
}

impl Painter<'_> {
    fn target(&mut self) -> Target<'_> {
        Target {
            surface: self.surface,
            clip: &self.clip,
        }
    }

    /// A rectangle of the painted area on the surface: mirrored in a
    /// mirrored window, then moved to the area's place. What to clip to.
    pub fn device(&self, rect: Rect) -> Rect {
        let rect = match self.mirror {
            Some(width) => Rect::new(width - rect.right, rect.top, width - rect.left, rect.bottom),
            None => rect,
        };
        rect.offset(self.ox, self.oy)
    }

    /// Where something `width` wide that is not reflected (a run of text,
    /// an icon) starts when it is at `x`: the left of its mirror image in
    /// a mirrored window.
    pub fn place(&self, x: i32, width: i32) -> i32 {
        match self.mirror {
            Some(total) => total - x - width,
            None => x,
        }
    }

    /// Paint with the mirroring off: the parts of something already
    /// placed ([`place`](Self::place)), in their own left-to-right order.
    pub fn unmirrored<R>(&mut self, paint: impl FnOnce(&mut Self) -> R) -> R {
        let mirror = self.mirror.take();
        let result = paint(self);
        self.mirror = mirror;
        result
    }

    pub fn fill(&mut self, rect: Rect, color: Rgb) {
        let rect = self.device(rect);
        let mono = gfx::MonoColors {
            foreground: 0,
            background: 0xFFFFFF,
        };
        self.target().fill_rect(
            rect,
            &gfx::Fill::Solid(color),
            gfx::R2_COPYPEN,
            (0, 0),
            mono,
        );
    }

    pub fn pixel(&mut self, x: i32, y: i32, color: Rgb) {
        let x = self.place(x, 1);
        let (ox, oy) = (self.ox, self.oy);
        self.target().plot(x + ox, y + oy, color, gfx::R2_COPYPEN);
    }

    pub fn hline(&mut self, x0: i32, x1: i32, y: i32, color: Rgb) {
        self.fill(Rect::new(x0, y, x1, y + 1), color);
    }

    pub fn vline(&mut self, x: i32, y0: i32, y1: i32, color: Rgb) {
        self.fill(Rect::new(x, y0, x + 1, y1), color);
    }

    /// Two-pixel 3D edge: outer top-left, inner top-left, outer
    /// bottom-right, inner bottom-right colours.
    pub fn edge(&mut self, rect: Rect, tl_outer: Rgb, tl_inner: Rgb, br_outer: Rgb, br_inner: Rgb) {
        let Rect {
            left,
            top,
            right,
            bottom,
        } = rect;
        self.hline(left, right - 1, top, tl_outer);
        self.vline(left, top, bottom - 1, tl_outer);
        self.hline(left, right, bottom - 1, br_outer);
        self.vline(right - 1, top, bottom, br_outer);
        self.hline(left + 1, right - 2, top + 1, tl_inner);
        self.vline(left + 1, top + 1, bottom - 2, tl_inner);
        self.hline(left + 1, right - 1, bottom - 2, br_inner);
        self.vline(right - 2, top + 1, bottom - 1, br_inner);
    }

    /// A flat one-pixel outline in `color` just inside `rect`.
    pub fn outline(&mut self, rect: Rect, color: Rgb) {
        crate::win32::theme::outline(self, rect, color);
    }

    /// The edge of a panel. Flat: a one-pixel outline.
    pub fn raised(&mut self, rect: Rect) {
        self.outline(rect, sys_color(16));
    }

    /// The edge of a button. Flat: a one-pixel outline.
    pub fn raised_button(&mut self, rect: Rect) {
        self.outline(rect, sys_color(16));
    }

    /// The edge of a field. Flat: a one-pixel outline, darker than a
    /// button's.
    pub fn sunken(&mut self, rect: Rect) {
        self.outline(rect, 0x7A7A7A);
    }

    pub fn text(&mut self, x: i32, y: i32, text: &[u8], color: Rgb, bold: bool) -> i32 {
        self.text_in(gfx::pick_face(13, bold), x, y, text, color)
    }

    /// Text in a given bitmap face.
    pub fn text_in(&mut self, face: &gfx::FontFace, x: i32, y: i32, text: &[u8], color: Rgb) -> i32 {
        let x = if self.mirror.is_some() { self.place(x, face.text_width(text)) } else { x };
        let (ox, oy) = (self.ox, self.oy);
        let mut target = self.target();
        gfx::draw_text(&mut target, face, x + ox, y + oy, text, color, false)
    }

    /// A line of UTF-16 text laid out in `face` (`ttfont::FaceLine`): the
    /// face's own glyphs, and TrueType's for what it lacks. Returns the
    /// advance.
    pub fn line_in(&mut self, face: &gfx::FontFace, x: i32, y: i32, line: &crate::win32::ttfont::FaceLine, color: Rgb) -> i32 {
        match line {
            crate::win32::ttfont::FaceLine::Bytes(bytes) => self.text_in(face, x, y, bytes, color),
            crate::win32::ttfont::FaceLine::Mixed(mixed) => {
                let x = self.place(x, mixed.width());
                let (ox, oy) = (self.ox, self.oy);
                let mut target = self.target();
                crate::win32::gdi::mixed::draw(&mut target, face, mixed, x + ox, y + oy, &mixed.advances, color, true);
                mixed.width()
            }
        }
    }

    /// Text in the face nearest `height` pixels (a heading, or text at a
    /// larger scale). Returns the advance.
    pub fn text_sized(&mut self, x: i32, y: i32, text: &[u8], color: Rgb, bold: bool, height: i32) -> i32 {
        self.text_in(gfx::pick_face(height, bold), x, y, text, color)
    }

    /// Text with `&` mnemonics underlined.
    pub fn mnemonic_text(&mut self, x: i32, y: i32, text: &[u8], color: Rgb) -> i32 {
        self.mnemonic_text_in(gfx::pick_face(13, false), x, y, text, color)
    }

    /// Text with `&` mnemonics underlined, in a given bitmap face.
    pub fn mnemonic_text_in(&mut self, face: &gfx::FontFace, x: i32, y: i32, text: &[u8], color: Rgb) -> i32 {
        if self.mirror.is_some() {
            // The whole label placed once, its characters left to right.
            let x = self.place(x, text_width_in(face, text));
            return self.unmirrored(|p| p.mnemonic_text_in(face, x, y, text, color));
        }
        let mut pen = x;
        let mut index = 0;
        while index < text.len() {
            let byte = text[index];
            if byte == b'&' && index + 1 < text.len() {
                index += 1;
                let ch = text[index];
                let w = face.advance(ch);
                if ch != b'&' {
                    self.hline(pen, pen + w, y + face.ascent + 1, color);
                }
                self.text_in(face, pen, y, &[ch], color);
                pen += w;
            } else {
                pen += self.text_in(face, pen, y, &[byte], color);
            }
            index += 1;
        }
        pen - x
    }

    /// Disabled (greyed) text: flat, in the grey-text colour.
    pub fn disabled_text(&mut self, x: i32, y: i32, text: &[u8]) {
        self.mnemonic_text(x, y, text, sys_color(17));
    }

    /// Disabled text in a given bitmap face.
    pub fn disabled_text_in(&mut self, face: &gfx::FontFace, x: i32, y: i32, text: &[u8]) {
        self.mnemonic_text_in(face, x, y, text, sys_color(17));
    }
}

/// The width of `text` in the face nearest `height` pixels.
pub fn text_width_sized(text: &[u8], bold: bool, height: i32) -> i32 {
    gfx::pick_face(height, bold).text_width(text)
}

/// The height of the face nearest `height` pixels (what `text_sized` draws).
pub fn face_height(height: i32, bold: bool) -> i32 {
    gfx::pick_face(height, bold).height
}

pub fn text_width(text: &[u8]) -> i32 {
    text_width_in(gfx::pick_face(13, false), text)
}

/// The width of a label with `&` mnemonics in a given bitmap face.
pub fn text_width_in(face: &gfx::FontFace, text: &[u8]) -> i32 {
    text.iter()
        .filter(|b| **b != b'&')
        .map(|b| face.advance(*b))
        .sum()
}

/// Run `paint` with a painter on `hwnd` (client or whole window area).
pub fn with_painter<R>(
    shared: &mut SharedState,
    hwnd: u32,
    client: bool,
    paint: impl FnOnce(&mut Painter<'_>) -> R,
) -> Option<R> {
    let (top, ox, oy, clip) = dc_geometry(&shared.gui, hwnd, client)?;
    ensure_surface(shared, top);
    // (A mirrored window's client area is painted mirrored, #821.)
    let mirror = shared.gui.window(hwnd).filter(|window| client && rtl::mirrored(window)).map(|window| client_size(window).0);
    let mut surface = shared.gdi.surfaces.remove(&top)?;
    let result = {
        let mut painter = Painter {
            surface: &mut surface,
            clip,
            ox,
            oy,
            mirror,
        };
        paint(&mut painter)
    };
    shared.gdi.surfaces.insert(top, surface);
    shared.gui.mark_dirty();
    Some(result)
}

/// Make sure a top-level window's backing surface matches its size.
pub fn ensure_surface(shared: &mut SharedState, top: u32) {
    let Some(window) = shared.gui.window(top) else {
        return;
    };
    let (w, h) = (window.width.max(1), window.height.max(1));
    match shared.gdi.surfaces.get_mut(&top) {
        Some(surface) => {
            if surface.width != w || surface.height != h {
                surface.resize(w, h, sys_color(15));
                shared.gui.mark_dirty();
            }
        }
        None => {
            let mut surface = Surface::new(w, h, 24);
            surface.pixels.fill(sys_color(15));
            shared.gdi.surfaces.insert(top, surface);
            shared.gui.mark_dirty();
        }
    }
    sync_surface_alpha(shared, top);
}

/// Make top-level window `top`'s surface keep an alpha byte when the
/// window is composed with it (a sheet of glass, a layered window's
/// picture with an alpha per pixel: `see_through`, #288), and drop it
/// when no longer.
pub fn sync_surface_alpha(shared: &mut SharedState, top: u32) {
    let Some(want) = shared.gui.window(top).map(crate::win32::see_through::wants_alpha) else {
        return;
    };
    if let Some(surface) = shared.gdi.surfaces.get_mut(&top) {
        if crate::win32::see_through::set_surface_alpha(surface, want) {
            shared.gui.mark_dirty();
        }
    }
}

pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_NCMOUSELEAVE: u32 = 0x02A2;
pub const WM_MOUSEHOVER: u32 = 0x02A1;
pub const WM_NCMOUSEHOVER: u32 = 0x02A0;
const SPI_GETMOUSEHOVERWIDTH: u32 = 0x62;
const SPI_SETMOUSEHOVERWIDTH: u32 = 0x63;
const SPI_GETMOUSEHOVERHEIGHT: u32 = 0x64;
const SPI_SETMOUSEHOVERHEIGHT: u32 = 0x65;
const SPI_GETMOUSEHOVERTIME: u32 = 0x66;
const SPI_SETMOUSEHOVERTIME: u32 = 0x67;

/// The hover rectangle and time (SPI_GETMOUSEHOVERWIDTH, HEIGHT, TIME;
/// Windows' 4 x 4 pixels and 400 ms until a program sets others): what
/// `TrackMouseEvent` TME_HOVER waits for. WinForms reads them
/// (SystemInformation.MouseHoverTime / MouseHoverSize) for its own hover
/// timers, and 0 there is an error (#757).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoverSettings {
    pub width: u32,
    pub height: u32,
    pub time: u32,
}

impl Default for HoverSettings {
    fn default() -> Self {
        Self { width: 4, height: 4, time: 400 }
    }
}

/// SystemParametersInfo's hover actions: Some(answer) for one of them.
fn hover_parameter(gui: &mut GuiState, memory: &mut dyn GuestMemory, action: u32, value: u32, data: u32) -> Option<u32> {
    let settings = gui.ext.get_mut::<HoverSettings>();
    let field = match action {
        SPI_GETMOUSEHOVERWIDTH | SPI_SETMOUSEHOVERWIDTH => &mut settings.width,
        SPI_GETMOUSEHOVERHEIGHT | SPI_SETMOUSEHOVERHEIGHT => &mut settings.height,
        SPI_GETMOUSEHOVERTIME | SPI_SETMOUSEHOVERTIME => &mut settings.time,
        _ => return None,
    };
    if action & 1 != 0 {
        // SET: uiParam is the new value (a time below the minimum,
        // USER_TIMER_MINIMUM, is taken as it).
        *field = if action == SPI_SETMOUSEHOVERTIME { value.max(10) } else { value };
        return Some(1);
    }
    if data == 0 {
        return Some(0);
    }
    let _ = memory.write_u32(data, *field);
    Some(1)
}

fn post_leave(gui: &mut GuiState, hwnd: u32, nonclient: bool) {
    if std::env::var_os("OTW_TRACE_INPUT").is_some() {
        eprintln!("[input] mouse leaves {hwnd:#x} (non-client {nonclient})");
    }
    if gui.window(hwnd).is_some() {
        let message = if nonclient { WM_NCMOUSELEAVE } else { WM_MOUSELEAVE };
        gui.queue.push_back(GuestMessage { hwnd, message, wparam: 0, lparam: 0 });
    }
}

/// The pointer is over `target` (its client area or not): the window
/// `TrackMouseEvent` watches gets WM_MOUSELEAVE once the pointer is
/// elsewhere (WM_NCMOUSELEAVE for a watch of its non-client area, once the
/// pointer is off its frame), and the watch ends (themed buttons stop
/// showing the pointer over them; WinForms' MouseLeave). Hover tracking
/// of another window, or of the other area, ends too. `target` 0: the
/// pointer is over none of the program's windows.
pub fn mouse_left(gui: &mut GuiState, target: u32, client: bool) {
    let watched = gui.mouse_leave;
    if watched != 0 && !(watched == target && client) {
        gui.mouse_leave = 0;
        post_leave(gui, watched, false);
    }
    let watched = gui.mouse_leave_nc;
    if watched != 0 && !(watched == target && !client) {
        gui.mouse_leave_nc = 0;
        post_leave(gui, watched, true);
    }
    if gui.mouse_hover.is_some_and(|h| h.hwnd != target || h.nonclient == client) {
        gui.mouse_hover = None;
    }
}

/// The pointer moved to (`x`, `y`) over `target`, hit-test code `hit`
/// (`route_input`): the watches it left end ([`mouse_left`]), and a hover
/// that is still tracked starts again once the pointer leaves its hover
/// rectangle.
fn pointer_moved(gui: &mut GuiState, target: u32, hit: i32, x: i32, y: i32, now: u64) {
    mouse_left(gui, target, hit == HTCLIENT);
    gui.pointer_over = Some((target, hit));
    let settings = *gui.ext.get::<HoverSettings>();
    let slack = ((settings.width / 2) as i32, (settings.height / 2) as i32);
    if let Some(hover) = &mut gui.mouse_hover {
        hover.hit = hit;
        if (x - hover.at.0).abs() > slack.0 || (y - hover.at.1).abs() > slack.1 {
            hover.at = (x, y);
            hover.due = now + u64::from(hover.time);
        }
    }
}

/// The pointer left all of this program's windows: it is over the
/// shell's (the taskbar, the desktop) or another program's now (#699).
/// Every watch ends with its WM_MOUSELEAVE or WM_NCMOUSELEAVE, as on
/// Windows, whatever is under the pointer; moves not yet routed are
/// dropped (they would bring the watch back). Whether a message was
/// posted (the program is to be woken).
pub fn pointer_left_program(gui: &mut GuiState) -> bool {
    gui.input.retain(|e| !matches!(e, RawInput::Move { .. }));
    pointer_gone(gui)
}

/// The pointer is over none of the program's windows: every watch ends.
fn pointer_gone(gui: &mut GuiState) -> bool {
    gui.pointer_over = Some((0, 0));
    let before = gui.queue.len();
    mouse_left(gui, 0, false);
    gui.queue.len() != before
}

/// Window `hwnd` was hidden or minimized: with the pointer no longer over
/// it, a watch of it or of one of its children ends (Windows: once the
/// window is not under the pointer, WM_MOUSELEAVE, #699).
fn window_left_pointer(gui: &mut GuiState, hwnd: u32) {
    let gone = |w: u32| w != 0 && (w == hwnd || is_descendant(gui, w, hwnd));
    let (client, nonclient) = (gone(gui.mouse_leave), gone(gui.mouse_leave_nc));
    let hover = gui.mouse_hover.is_some_and(|h| gone(h.hwnd));
    let pointer = gui.pointer_over.is_some_and(|(w, _)| gone(w));
    if client {
        let watched = std::mem::take(&mut gui.mouse_leave);
        post_leave(gui, watched, false);
    }
    if nonclient {
        let watched = std::mem::take(&mut gui.mouse_leave_nc);
        post_leave(gui, watched, true);
    }
    if hover {
        gui.mouse_hover = None;
    }
    if pointer {
        gui.pointer_over = Some((0, 0));
    }
}

/// The hover message of a tracked hover that is due, for `thread`: once,
/// and the hover tracking ends.
fn take_hover(gui: &mut GuiState, now: u64, thread: u32, filter: MessageFilter, remove: bool) -> Option<GuestMessage> {
    let hover = gui.mouse_hover.filter(|h| h.due <= now && owned_by(gui, h.hwnd, thread))?;
    if gui.window(hover.hwnd).is_none() {
        gui.mouse_hover = None;
        return None;
    }
    let message = hover_message(gui, hover);
    if !matches_filter(&message, filter.hwnd, filter.min, filter.max, gui) {
        return None;
    }
    if remove {
        gui.mouse_hover = None;
    }
    Some(message)
}

fn hover_message(gui: &GuiState, hover: crate::win32::MouseHover) -> GuestMessage {
    if hover.nonclient {
        GuestMessage { hwnd: hover.hwnd, message: WM_NCMOUSEHOVER, wparam: hover.hit as u32, lparam: make_long(hover.at.0, hover.at.1) }
    } else {
        let (x, y) = rtl::screen_to_client(gui, hover.hwnd, hover.at.0, hover.at.1);
        GuestMessage { hwnd: hover.hwnd, message: WM_MOUSEHOVER, wparam: key_flags(gui), lparam: make_long(x, y) }
    }
}

fn hover_for(gui: &GuiState, thread: u32) -> Option<u64> {
    gui.mouse_hover.filter(|h| owned_by(gui, h.hwnd, thread)).map(|h| h.due)
}

/// [`hover_for`], for a GetMessage call with this filter.
fn hover_for_filter(gui: &GuiState, thread: u32, filter: MessageFilter) -> Option<u64> {
    let hover = gui.mouse_hover.filter(|h| owned_by(gui, h.hwnd, thread) && gui.window(h.hwnd).is_some())?;
    matches_filter(&hover_message(gui, hover), filter.hwnd, filter.min, filter.max, gui).then_some(hover.due)
}

/// TrackMouseEvent(&TRACKMOUSEEVENT { cbSize, dwFlags, hwndTrack,
/// dwHoverTime }): TME_LEAVE watches the window's client area
/// (WM_MOUSELEAVE, see [`mouse_left`]), with TME_NONCLIENT its non-client
/// area (WM_NCMOUSELEAVE); TME_HOVER asks for WM_MOUSEHOVER (or
/// WM_NCMOUSEHOVER) once the pointer rests on it; TME_CANCEL stops, and
/// TME_QUERY says what is watched. A leave watch asked for a window the
/// pointer is not over (any more) gets its message at once, as on
/// Windows. The window handle is at 8 in both the 32- and 64-bit
/// structure; the hover time after it (12, or 16 in the 64-bit one).
pub fn track_mouse_event(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32) -> u32 {
    const TME_HOVER: u32 = 1;
    const TME_LEAVE: u32 = 2;
    const TME_NONCLIENT: u32 = 0x10;
    const TME_QUERY: u32 = 0x4000_0000;
    const TME_CANCEL: u32 = 0x8000_0000;
    let Some(flags) = memory.read_u32(va + 4) else { return 0 };
    let size = memory.read_u32(va).unwrap_or(16);
    let time_at = if size >= 24 { 16 } else { 12 };
    let hwnd = memory.read_u32(va + 8).unwrap_or(0);
    if std::env::var_os("OTW_TRACE_INPUT").is_some() {
        eprintln!("[input] TrackMouseEvent {flags:#x} {hwnd:#x}");
    }
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let now = shared.ticks();
    let gui = &mut shared.gui;
    let nonclient = flags & TME_NONCLIENT != 0;
    if flags & TME_QUERY != 0 {
        let (watched, mut found) = match (gui.mouse_leave, gui.mouse_leave_nc) {
            (0, 0) => (0, 0),
            (0, nc) => (nc, TME_LEAVE | TME_NONCLIENT),
            (client, _) => (client, TME_LEAVE),
        };
        let mut hover_time = 0;
        let watched = match gui.mouse_hover {
            Some(h) if watched == 0 || watched == h.hwnd => {
                found |= TME_HOVER | if h.nonclient { TME_NONCLIENT } else { 0 };
                hover_time = h.time;
                h.hwnd
            }
            _ => watched,
        };
        let _ = memory.write_u32(va + 4, found);
        let _ = memory.write_u32(va + 8, watched);
        if size >= 24 {
            let _ = memory.write_u32(va + 12, 0);
        }
        let _ = memory.write_u32(va + time_at, hover_time);
        return 1;
    }
    if flags & TME_CANCEL != 0 {
        if flags & TME_LEAVE != 0 {
            let watch = if nonclient { &mut gui.mouse_leave_nc } else { &mut gui.mouse_leave };
            if *watch == hwnd {
                *watch = 0;
            }
        }
        if flags & TME_HOVER != 0 && gui.mouse_hover.is_some_and(|h| h.hwnd == hwnd) {
            gui.mouse_hover = None;
        }
        return 1;
    }
    if flags & (TME_LEAVE | TME_HOVER) != 0 && gui.window(hwnd).is_none() {
        shared.last_error = 1400; // ERROR_INVALID_WINDOW_HANDLE
        return 0;
    }
    // Whether the pointer is over the area asked for (unknown before the
    // program saw the pointer at all: taken as over).
    let over = gui.pointer_over.is_none_or(|(w, hit)| w == hwnd && (hit == HTCLIENT) != nonclient);
    if flags & TME_LEAVE != 0 {
        if over {
            if nonclient {
                gui.mouse_leave_nc = hwnd;
            } else {
                gui.mouse_leave = hwnd;
            }
        } else {
            // The pointer is elsewhere (it left before the program asked,
            // #699): the leave comes at once.
            if nonclient && gui.mouse_leave_nc == hwnd {
                gui.mouse_leave_nc = 0;
            } else if !nonclient && gui.mouse_leave == hwnd {
                gui.mouse_leave = 0;
            }
            post_leave(gui, hwnd, nonclient);
        }
    }
    if flags & TME_HOVER != 0 && over {
        // HOVER_DEFAULT (and 0, as Wine has it): the system's hover time.
        let asked = memory.read_u32(va + time_at).unwrap_or(u32::MAX);
        let time = if asked == u32::MAX || asked == 0 { gui.ext.get::<HoverSettings>().time } else { asked };
        let hit = gui.pointer_over.map_or(if nonclient { 2 } else { HTCLIENT }, |(_, hit)| hit);
        gui.mouse_hover = Some(crate::win32::MouseHover { hwnd, nonclient, time, at: gui.cursor, hit, due: now + u64::from(time) });
    }
    1
}

/// A control's client edge (WS_EX_CLIENTEDGE): its outer and inner
/// line. In a themed program (comctl32 6) the theme's field border, in
/// the accent while the control has the focus, as a themed Windows draws
/// edit boxes' and lists' borders; else a grey line and the window
/// colour. An up-down beside an edit draws its buddy's (#645).
pub fn client_edge_colours(shared: &SharedState, hwnd: u32) -> (u32, u32) {
    // (High contrast: the line in the scheme's window text colour, #1051.)
    let line = if crate::win32::access::high_contrast() { sys_color(8) } else { 0x7A7A7A };
    let classic = (line, sys_color(5));
    let Some(window) = shared.gui.window(hwnd) else { return classic };
    // (High contrast, or a window themed off: classic, #1051.)
    if !shared.uxtheme.window_themed(hwnd) {
        return classic;
    }
    use crate::win32::uxtheme::look::{field, Field};
    let state = if window.disabled {
        Field::Disabled
    } else if shared.gui.focus_hwnd == hwnd {
        Field::Focused
    } else {
        Field::Normal
    };
    let look = field(state);
    (look.border.unwrap_or(classic.0), look.fill.unwrap_or(classic.1))
}

/// Draw the non-client area: frame, caption, menu bar, edges and scroll bars.
/// A caption's title past the code page laid out in the caption's face,
/// what the face lacks linked (as TextOutW draws it), cut with "..." to
/// the room before the caption's buttons; `None` for a title the code
/// page holds, drawn as bytes (#727).
pub fn caption_title(shared: &SharedState, window: &GuestWindow) -> Option<crate::win32::ttfont::FaceLine> {
    use crate::win32::ttfont::FaceLine;
    let units: Vec<u16> = window.title.encode_utf16().collect();
    if !crate::win32::ttfont::beyond_bitmap(&units) {
        return None;
    }
    let face = gfx::pick_face(13, false);
    let frame = frame_width(window.style, window.ex_style);
    let tool = window.ex_style & WS_EX_TOOLWINDOW != 0;
    let text_x = if window.style & WS_SYSMENU != 0 && !tool { frame + 20 } else { frame + 3 };
    let (close, max, min) = caption_buttons_ltr(window);
    let limit = min.or(max).or(close).map(|r| r.left - 2).unwrap_or(window.width - frame);
    let room = limit - text_x;
    let line = FaceLine::new_in(shared, face, &units);
    let FaceLine::Mixed(mixed) = &line else { return Some(line) };
    if mixed.width() <= room {
        return Some(line);
    }
    // The characters that fit with "..." after them.
    let room = room - face.text_width(b"...");
    // In the characters' order (a shaped line's pieces are in visual
    // order): each code unit's width, a surrogate pair's second none.
    let (mut used, mut keep) = (0, 0);
    for (u, &advance) in mixed.unit_advances().iter().enumerate() {
        if used + advance > room {
            break;
        }
        used += advance;
        keep = u + 1;
    }
    let shown: Vec<u16> = units[..keep].iter().copied().chain("...".encode_utf16()).collect();
    Some(FaceLine::new_in(shared, face, &shown))
}

pub fn paint_nc(shared: &mut SharedState, hwnd: u32) {
    let Some(window) = shared.gui.window(hwnd).cloned() else {
        return;
    };
    let active = {
        let top = shared.gui.top_level_for(hwnd).unwrap_or(hwnd);
        shared.gui.active_hwnd == top
            || shared
                .gui
                .windows
                .iter()
                .any(|w| w.hwnd == shared.gui.active_hwnd && w.owner == top)
    };
    let menu_items = if has_menu_bar(&window) {
        shared
            .gui
            .menus
            .get(&window.menu)
            .map(|menu| menu.items.clone())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    // The menu bar's labels, laid out before painting: whole, what the
    // menu's face lacks in linked fonts (#771).
    let menu_lines = crate::win32::menu::bar_lines(shared, &menu_items);
    let (menu_rects, _) = crate::win32::menu::bar_item_rects(shared, &window);
    let hot = shared
        .gui
        .menu_bar_hot
        .filter(|(h, _)| *h == hwnd)
        .map(|(_, i)| i);
    // The caption shows the window's own icon (#875): the one WM_SETICON
    // gave it, else its class's, 16 pixels; else the generic one.
    let own_icon = crate::win32::icon::of_window(&shared.gui, &window).map(|(small, _)| small);
    if window.nc_override.is_some() {
        // The program draws its own frame.
        return;
    }
    let themed_edge = shared.uxtheme.window_themed(hwnd).then(|| client_edge_colours(shared, hwnd));
    let caption_line = (window.style & WS_CAPTION == WS_CAPTION).then(|| caption_title(shared, &window)).flatten();
    with_painter(shared, hwnd, false, |p| {
        let (w, h) = (window.width, window.height);
        let frame = frame_width(window.style, window.ex_style);
        // A mirrored window's non-client area is the mirror image of its
        // parts' places (#811): x measured from its right edge.
        let rtl = rtl::mirrored(&window);
        let near = |x: i32, width: i32| if rtl { w - x - width } else { x };
        let mut y = 0;
        if frame >= 3 {
            // Flat and dark: a one-pixel outline (the accent while the
            // window is in use), the rest of the frame the caption's
            // colour. A top-level window's wide frame shows only its top
            // and the pixel next to its client area (#896): the outline
            // goes round what shows (`shown_bounds`), the caption's colour
            // filling the frame's top under it.
            let fill = crate::win32::theme::caption(active);
            for inset in 1..frame {
                p.outline(Rect::new(inset, inset, w - inset, h - inset), fill);
            }
            // (Maximized, no frame shows: no outline.)
            if !window.maximized || !wide_frame(window.style) {
                p.outline(shown_bounds(&window), crate::win32::theme::frame_outline(active));
            }
            y = frame;
        } else if frame == 1 {
            p.hline(0, w, 0, sys_color(6));
            p.hline(0, w, h - 1, sys_color(6));
            p.vline(0, 0, h, sys_color(6));
            p.vline(w - 1, 0, h, sys_color(6));
            y = 1;
        }
        if window.style & WS_CAPTION == WS_CAPTION {
            let caption = CAPTION_HEIGHT;
            let bar = Rect::new(frame, y, w - frame, y + caption);
            p.fill(bar, if active { sys_color(2) } else { sys_color(3) });
            let text_color = if active { sys_color(9) } else { sys_color(19) };
            let mut text_x = frame + 3;
            if shows_caption_icon(&window) {
                let icon_x = near(frame + 2, CAPTION_ICON);
                let icon_y = y + (caption - CAPTION_ICON) / 2;
                match &own_icon {
                    Some(icon) => {
                        for (index, pixel) in icon.pixels.iter().enumerate() {
                            if let Some(rgb) = pixel {
                                let (ix, iy) =
                                    (index as i32 % icon.width, index as i32 / icon.width);
                                p.pixel(icon_x + ix, icon_y + iy, *rgb);
                            }
                        }
                    }
                    None => draw_small_icon(p, icon_x, icon_y),
                }
                text_x = frame + CAPTION_ICON_WIDTH + 1;
            }
            let (close, max, min) = caption_buttons_ltr(&window);
            let help = help_button(&window).map(|r| rtl::window_rect_flip(&window, r));
            let limit = min
                .or(max)
                .or(help)
                .or(close)
                .map(|r| r.left - 2)
                .unwrap_or(w - frame);
            let face = gfx::pick_face(13, false);
            let text_y = y + (caption - face.height) / 2;
            match caption_line {
                Some(line) => {
                    let width = line.width(face);
                    p.line_in(face, near(text_x, width), text_y, &line, text_color);
                }
                None => {
                    let title = &crate::win32::unicode::string_to_ansi(&window.title)[..];
                    let mut shown = title.to_vec();
                    while !shown.is_empty() && text_x + face.text_width(&shown) > limit {
                        shown.pop();
                    }
                    if shown.len() < title.len() && shown.len() > 3 {
                        shown.truncate(shown.len() - 3);
                        shown.extend_from_slice(b"...");
                    }
                    // (Right-aligned beside a mirrored window's icon.)
                    p.text(near(text_x, face.text_width(&shown)), text_y, &shown, text_color, false);
                }
            }
            let (close, max, min) = caption_buttons(&window);
            for (rect, glyph) in [
                (close, 0u8),
                (max, if window.maximized { 3 } else { 1 }),
                (min, 2),
                (help_button(&window), crate::win32::theme::GLYPH_HELP),
            ] {
                if let Some(rect) = rect {
                    crate::win32::theme::caption_button(p, rect, glyph, active, false);
                }
            }
            y += caption;
        }
        if has_menu_bar(&window) {
            // Its rows (#897: a bar too narrow for its items wraps) and
            // the line under them.
            let height = MENU_HEIGHT + window.menu_rows * MENU_BUTTON;
            // (A window too low for them: as far as its bottom frame.)
            let bar = Rect::new(frame, y, w - frame, (y + height).min(h - frame));
            p.fill(bar, sys_color(4));
            let face = crate::win32::menu::menu_face();
            for (index, ((item, label), item_rect)) in menu_items.iter().zip(&menu_lines).zip(&menu_rects).enumerate() {
                // (Items changed since the bar was laid out, in a row it
                // does not have yet: at DrawMenuBar.)
                if item_rect.bottom > bar.bottom - 1 {
                    continue;
                }
                // (Right to left in a mirrored window, #811.)
                let x = item_rect.left + crate::win32::menu::BAR_ITEM_PAD / 2;
                let disabled = item.flags & 0x3 != 0;
                let color = if hot == Some(index as i32) {
                    crate::win32::theme::rounded(p, *item_rect, 2, crate::win32::theme::menu_hot());
                    sys_color(7)
                } else if disabled {
                    crate::win32::theme::text_disabled()
                } else {
                    sys_color(7)
                };
                crate::win32::menu::draw_menu_line(p, face, x, item_rect.top + 3, label, color);
            }
            if y + height <= h - frame {
                p.hline(frame, w - frame, y + height - 1, crate::win32::theme::border());
            }
            y = bar.bottom;
        }
        let edge_rect = Rect::new(frame, y, w - frame, h - frame);
        // (Not in a window too small for it, #1018.)
        if window.ex_style & WS_EX_CLIENTEDGE != 0 && window_fit(&window).client_edge {
            // Two pixels: a top-level window's in its frame's colour; a
            // control's a grey line and its own (window) colour inside.
            let (outer, inner) = if window.style & WS_CHILD == 0 {
                let fill = crate::win32::theme::caption(active);
                (fill, fill)
            } else if let Some(edge) = themed_edge {
                edge
            } else {
                (0x7A7A7A, sys_color(5))
            };
            p.outline(edge_rect, outer);
            let inside = edge_rect.inflate(-1, -1);
            p.outline(inside, inner);
            // Scroll bars run up to the grey line.
            let style = fitted_bars(&window, scroll_style(&window));
            if style & WS_VSCROLL != 0 {
                let x = if rtl::scroll_bar_left(window.ex_style) { inside.left } else { inside.right - 1 };
                p.vline(x, inside.top, inside.bottom, crate::win32::theme::scroll_track());
            }
            if style & WS_HSCROLL != 0 {
                p.hline(inside.left, inside.right, inside.bottom - 1, crate::win32::theme::scroll_track());
            }
        } else if window.ex_style & WS_EX_STATICEDGE != 0 {
            p.hline(
                edge_rect.left,
                edge_rect.right,
                edge_rect.top,
                sys_color(16),
            );
            p.vline(
                edge_rect.left,
                edge_rect.top,
                edge_rect.bottom,
                sys_color(16),
            );
            p.hline(
                edge_rect.left,
                edge_rect.right,
                edge_rect.bottom - 1,
                sys_color(20),
            );
            p.vline(
                edge_rect.right - 1,
                edge_rect.top,
                edge_rect.bottom,
                sys_color(20),
            );
        }
        // (The vertical bar at a mirrored window's left, #811, or a
        // WS_EX_LEFTSCROLLBAR one's, #1038.)
        let (vertical, horizontal, corner) = rtl::scroll_bar_rects(&window, scroll_style(&window));
        if let Some(rect) = vertical {
            let (min, max, pos, page) = window.scroll[1];
            draw_scroll_bar_arrows(p, rect, true, min, max, pos, page, window.scroll_disabled[1]);
        }
        if let Some(rect) = horizontal {
            let (min, max, pos, page) = window.scroll[0];
            // (A mirrored window's runs from its right, drawn as its
            // mirror image in its own rectangle, #821.)
            let saved = p.mirror;
            p.mirror = rtl::mirrored(&window).then_some(rect.left + rect.right);
            draw_scroll_bar_arrows(p, rect, false, min, max, pos, page, window.scroll_disabled[0]);
            p.mirror = saved;
        }
        if let Some(rect) = corner {
            p.fill(rect, crate::win32::theme::scroll_track());
        }
    });
}

fn draw_small_icon(p: &mut Painter<'_>, x: i32, y: i32) {
    // A generic application glyph: a window outline with an accent bar.
    let window = Rect::sized(x + 2, y + 3, 12, 10);
    p.outline(window, crate::win32::theme::text_dim());
    p.fill(
        Rect::sized(window.left, window.top, window.width(), 3),
        crate::win32::theme::accent(),
    );
}

/// Draw a caption button of an active window. Glyphs: 0 close,
/// 1 maximize, 2 minimize, 3 restore.
pub fn caption_button(p: &mut Painter<'_>, rect: Rect, glyph: u8) {
    crate::win32::theme::caption_button(p, rect, glyph, true, false);
}

/// Scroll bar geometry: (thumb start, thumb size) along the axis, as
/// Windows places it (`scrollinfo::thumb`); none with no range or no
/// room for one.
pub fn scroll_thumb(length: i32, min: i32, max: i32, pos: i32, page: u32) -> Option<(i32, i32)> {
    let track = length - 2 * SCROLL_SIZE.min(length / 2);
    if max <= min || track < 8 {
        return None;
    }
    let (top, bottom) = scrollinfo::thumb(length, SCROLL_SIZE, min, max, pos, page);
    Some((top, bottom - top))
}

pub fn draw_scroll_bar(
    p: &mut Painter<'_>,
    rect: Rect,
    vertical: bool,
    min: i32,
    max: i32,
    pos: i32,
    page: u32,
) {
    draw_scroll_bar_arrows(p, rect, vertical, min, max, pos, page, 0);
}

/// A scroll bar whose arrows EnableScrollBar may have disabled
/// (`disabled`: ESB_DISABLE_LTUP 1, ESB_DISABLE_RTDN 2): a disabled arrow
/// is drawn greyed, and a bar with both disabled has no thumb (#859).
#[allow(clippy::too_many_arguments)]
pub fn draw_scroll_bar_arrows(
    p: &mut Painter<'_>,
    rect: Rect,
    vertical: bool,
    min: i32,
    max: i32,
    pos: i32,
    page: u32,
    disabled: u8,
) {
    let length = if vertical {
        rect.height()
    } else {
        rect.width()
    };
    let arrow_size = SCROLL_SIZE.min(length / 2);
    let disabled = if scroll_range_empty(min, max, page) { ESB_DISABLE_BOTH } else { disabled & ESB_DISABLE_BOTH };
    crate::win32::theme::scroll_bar(
        p,
        rect,
        vertical,
        arrow_size,
        if disabled == ESB_DISABLE_BOTH { None } else { scroll_thumb(length, min, max, pos, page) },
        (disabled & 1 == 0, disabled & 2 == 0),
    );
}

/// EnableScrollBar's wArrows: both arrows disabled.
pub const ESB_DISABLE_BOTH: u8 = 3;

/// EnableWindow: whether the window was disabled before (no window:
/// false).
pub fn enable_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, enable: bool) -> bool {
    let previous = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(window) = shared.gui.window_mut(hwnd) else {
            return false;
        };
        let previous = window.disabled;
        window.disabled = !enable;
        if previous != window.disabled {
            window.nc_dirty = true;
        }
        previous
    };
    if previous == enable {
        // A window disabled while it has the mouse is told WM_CANCELMODE
        // first, whose DefWindowProc lets the capture go (#940, run
        // 50496517569).
        if !enable && ctx.shared.borrow().gui.capture == hwnd {
            send(ctx, memory, hwnd, WM_CANCELMODE, 0, 0);
        }
        send(ctx, memory, hwnd, WM_ENABLE, enable as u32, 0);
        invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, None, true, false);
        if !enable {
            let focus = ctx.shared.borrow().gui.focus_hwnd;
            if focus == hwnd || is_descendant(&ctx.shared.borrow().gui, focus, hwnd) {
                set_focus(ctx, memory, 0);
            }
        }
    }
    previous
}

/// A bar's disabled arrows after EnableScrollBar(`arrows`):
/// ESB_ENABLE_BOTH (0) enables both, anything else disables those it
/// names on top of the ones disabled already. Windows (#859, run
/// 50364178613): after ESB_DISABLE_LTUP GetScrollBarInfo says the first
/// button and the part before the thumb unavailable, after
/// ESB_DISABLE_RTDN on top of it the whole bar.
pub fn enable_scroll_bar_arrows(disabled: u8, arrows: u8) -> u8 {
    if arrows & ESB_DISABLE_BOTH == 0 {
        0
    } else {
        (disabled | arrows) & ESB_DISABLE_BOTH
    }
}

/// A scroll bar's position kept inside its range: from `min` to a page
/// short of `max` (max - (page - 1)), as SetScrollInfo keeps it.
pub fn scroll_position(min: i32, max: i32, page: u32, pos: i32) -> i32 {
    let last = max.saturating_sub((page as i32 - 1).max(0)).max(min);
    pos.clamp(min, last)
}

/// Whether a bar's range gives nothing to scroll: its page holds it all.
/// Such a bar is shown only when asked to stay (SIF_DISABLENOSCROLL, a
/// list box's LBS_DISABLENOSCROLL, a multiline edit's bars), disabled.
pub fn scroll_range_empty(min: i32, max: i32, page: u32) -> bool {
    max <= min || (page > 0 && (max as i64 - min as i64 + 1) <= page as i64)
}

// ── Messaging ────────────────────────────────────────────────────────────

/// Call a window procedure. Rust-backed procedures are dispatched directly;
/// everything else runs as guest code.
pub fn call_wndproc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    proc_va: u32,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    if proc_va == 0 {
        return 0;
    }
    if let Some(name) = ctx.procs.get(&proc_va).cloned() {
        let args = [hwnd, msg, wparam, lparam];
        return builtin_proc(ctx, memory, &name, &args);
    }
    crate::win32::unicode::call_proc(ctx, memory, proc_va, hwnd, msg, wparam, lparam).unwrap_or(0)
}

/// WM_PRINT / WM_PRINTCLIENT (`flags`: PRF_*) to a built-in control: it
/// paints itself, then its client area is copied into `target`. Without
/// PRF_CHILDREN its children are left out, as a control answering
/// WM_PRINTCLIENT(PRF_CLIENT) paints only itself (#780): it paints its
/// whole client area, under its children too, that picture is taken and
/// the screen put back, its children's pixels and what was left to paint
/// untouched, and the picture drawn into `target`. A transparent toolbar
/// in a rebar asks this of the rebar while it paints (its DC on the same
/// surface), and got its own old pixels back before.
fn print_client(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, hwnd: u32, target: u32, flags: u32) {
    const PRF_CHILDREN: u32 = 0x10;
    let Some((width, height)) = ctx.shared.borrow().gui.window(hwnd).map(client_size) else { return };
    let call = |memory: &mut dyn GuestMemory, dll: &str, function: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, dll, &crate::kernel::pe::ImportName::ByName(function.into()), args, 0)
            .map(|o| o.value)
            .unwrap_or(0)
    };
    let copy = |memory: &mut dyn GuestMemory| {
        let dc = call(memory, "USER32.dll", "GetDC", &[hwnd]);
        if dc != 0 {
            call(memory, "GDI32.dll", "BitBlt", &[target, 0, 0, width as u32, height as u32, dc, 0, 0, 0x00CC_0020]);
            call(memory, "USER32.dll", "ReleaseDC", &[hwnd, dc]);
        }
    };
    let with_children = flags & PRF_CHILDREN != 0 || {
        let shared = ctx.shared.borrow();
        !children(&shared.gui, hwnd).iter().any(|&c| shared.gui.window(c).is_some_and(|w| w.visible))
    };
    let saved = if with_children { None } else { Painted::save(ctx, hwnd) };
    let Some(saved) = saved else {
        {
            let mut shared = ctx.shared.borrow_mut();
            invalidate(&mut shared.gui, hwnd, None, true, false);
        }
        builtin_proc(ctx, memory, name, &[hwnd, WM_PAINT, 0, 0]);
        copy(memory);
        return;
    };
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.style &= !WS_CLIPCHILDREN;
        window.update = Region::from_rect(Rect::new(0, 0, width, height));
        window.erase = true;
    }
    builtin_proc(ctx, memory, name, &[hwnd, WM_PAINT, 0, 0]);
    let picture = saved.picture(ctx, width, height);
    saved.restore(ctx, hwnd);
    crate::win32::gdi::draw_frame(ctx, memory, target, width, height, &picture);
}

/// What a control's own painting for WM_PRINTCLIENT changes, kept to be
/// put back: its style, what is left to paint, and the pixels of its
/// client area on its top-level window's surface.
struct Painted {
    style: u32,
    update: Region,
    erase: bool,
    top: u32,
    /// The client area's origin on the surface, and the part of it
    /// there.
    origin: (i32, i32),
    area: Rect,
    pixels: Vec<u32>,
}

impl Painted {
    fn save(ctx: &ApiContext, hwnd: u32) -> Option<Self> {
        let mut shared = ctx.shared.borrow_mut();
        let shared = &mut *shared;
        let (top, ox, oy, _) = dc_geometry(&shared.gui, hwnd, true)?;
        let window = shared.gui.window(hwnd)?;
        let (w, h) = client_size(window);
        let (style, update, erase) = (window.style, window.update.clone(), window.erase);
        ensure_surface(shared, top);
        let surface = shared.gdi.surfaces.get(&top)?;
        let area = Rect::sized(ox, oy, w, h).intersect(&surface.bounds());
        let area = if area.is_empty() { Rect::new(0, 0, 0, 0) } else { area };
        let mut pixels = Vec::with_capacity((area.width().max(0) * area.height().max(0)) as usize);
        for y in area.top..area.bottom {
            let row = (y * surface.width) as usize;
            pixels.extend_from_slice(&surface.pixels[row + area.left as usize..row + area.right as usize]);
        }
        Some(Self { style, update, erase, top, origin: (ox, oy), area, pixels })
    }

    /// The client area (`width` x `height`) as painted now: the face
    /// where it is off the surface.
    fn picture(&self, ctx: &ApiContext, width: i32, height: i32) -> Vec<u32> {
        let mut picture = vec![sys_color(15); (width.max(0) * height.max(0)) as usize];
        let shared = ctx.shared.borrow();
        let Some(surface) = shared.gdi.surfaces.get(&self.top) else { return picture };
        for y in self.area.top..self.area.bottom.min(surface.height) {
            for x in self.area.left..self.area.right.min(surface.width) {
                let (cx, cy) = (x - self.origin.0, y - self.origin.1);
                if cx < width && cy < height {
                    picture[(cy * width + cx) as usize] = surface.pixels[(y * surface.width + x) as usize] & 0xFF_FFFF;
                }
            }
        }
        picture
    }

    fn restore(self, ctx: &ApiContext, hwnd: u32) {
        let mut shared = ctx.shared.borrow_mut();
        let shared = &mut *shared;
        if let Some(window) = shared.gui.window_mut(hwnd) {
            window.style = self.style;
            window.update = self.update;
            window.erase = self.erase;
        }
        if let Some(surface) = shared.gdi.surfaces.get_mut(&self.top) {
            if surface.bounds().intersect(&self.area) == self.area {
                let width = self.area.width().max(0) as usize;
                for (n, y) in (self.area.top..self.area.bottom).enumerate() {
                    let row = (y * surface.width + self.area.left) as usize;
                    surface.pixels[row..row + width].copy_from_slice(&self.pixels[n * width..(n + 1) * width]);
                }
            }
        }
        shared.gui.mark_dirty();
    }
}

fn builtin_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> u32 {
    let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
    // WM_PRINT / WM_PRINTCLIENT to a built-in control: paint it, then copy
    // its client area into the caller's DC (double-buffered painting).
    if matches!(msg, 0x0317 | 0x0318)
        && name.starts_with("OTW_")
        && !matches!(name, "OTW_SubclassProc" | "OTW_MenuProc")
        && (msg == 0x0318 || lparam & 0x4 != 0)
    {
        print_client(ctx, memory, name, hwnd, wparam, lparam);
        return 0;
    }
    // The leaves' window classes (the common controls').
    if let Some(value) = crate::win32::dlls::registry::window_proc(ctx, &mut *memory, name, hwnd, msg, wparam, lparam) {
        return value;
    }
    match name {
        "DefWindowProcA" | "DefMDIChildProcA" => {
            def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        "DefFrameProcA" => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "DefDlgProcA" => {
            crate::win32::controls::def_dlg_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        "OTW_MenuProc" => crate::win32::menu::menu_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_ComboBoxExProc" => crate::win32::controls::combo_ex_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_ProgressProc" => crate::win32::controls::progress_proc(ctx, memory, hwnd, msg, wparam, lparam),
        // Tooltips: tools are accepted and never shown.
        "OTW_TooltipProc" => match msg {
            0x0404 | 0x0432 => 1,     // TTM_ADDTOOLA/W
            0x0400..=0x04FF => 0,     // the other TTM_* messages
            _ => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        },
        "OTW_MDIClientProc" => def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_ConsoleProc" => crate::win32::console::host::window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        "OTW_OleClipboardProc" => crate::win32::clipboard::ole_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
        other => {
            crate::win32::controls::control_proc(ctx, memory, other, hwnd, msg, wparam, lparam)
        }
    }
}

pub const WM_DISPLAYCHANGE: u32 = 0x007E;
/// How many values wsprintfA reads after its format.
const WSPRINTF_VALUES: usize = 16;

/// The host changed the screen's size to `width` x `height`: the program
/// sees the new size at once (GetSystemMetrics, the work area), and each
/// top-level window is told when its thread next looks for messages.
pub fn screen_changed(gui: &mut GuiState, width: i32, height: i32) {
    if gui.screen == (width, height) {
        return;
    }
    gui.screen = (width, height);
    gui.display_pending = gui.windows.iter().filter(|w| w.parent == 0 && w.style & WS_CHILD == 0).map(|w| w.hwnd).collect();
    gui.mark_dirty();
}

/// Tell this thread's top-level windows the screen changed (as Windows
/// broadcasts it): maximized windows fill the new work area, then every
/// one gets WM_DISPLAYCHANGE (bits a pixel; the width and height).
fn display_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if ctx.shared.borrow().gui.display_pending.is_empty() {
        return;
    }
    let thread = memory.current_thread();
    let (mine, screen) = {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        let mut mine = Vec::new();
        let pending = std::mem::take(&mut gui.display_pending);
        for hwnd in pending {
            if owned_by(gui, hwnd, thread) {
                mine.push(hwnd);
            } else if gui.window(hwnd).is_some() {
                gui.display_pending.push(hwnd);
            }
        }
        (mine, gui.screen)
    };
    let (sw, sh) = screen;
    for hwnd in mine {
        let maximized = ctx.shared.borrow().gui.window(hwnd).filter(|w| w.maximized && !w.minimized).map(|w| frame_width(w.style, 0));
        if let Some(frame) = maximized {
            set_window_pos(ctx, memory, hwnd, 0, -frame, -frame, sw + 2 * frame, sh - TASKBAR_HEIGHT + 2 * frame, 0x0004 | 0x0010 | 0x0020);
        }
        send(ctx, memory, hwnd, WM_DISPLAYCHANGE, crate::win32::adapter::BITS, make_long(sw, sh));
    }
}

/// Synchronously send a message to a window.
pub fn send(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    if hwnd == 0xFFFF {
        let tops: Vec<u32> = {
            let shared = ctx.shared.borrow();
            shared
                .gui
                .windows
                .iter()
                .filter(|w| w.parent == 0 || w.style & WS_CHILD == 0)
                .map(|w| w.hwnd)
                .collect()
        };
        for top in tops {
            send(ctx, memory, top, msg, wparam, lparam);
        }
        return 1;
    }
    deliver(ctx, memory, hwnd, msg, wparam, lparam, true)
}

/// A message to `hwnd`'s procedure: sent (`sent`: SendMessage, with the
/// WH_CALLWNDPROC(RET) hooks, #793) or dispatched from the queue.
fn deliver(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32, sent: bool) -> u32 {
    let (proc_va, hooks, foreign) = {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        // (Another thread's message being delivered: this send is it.)
        let foreign = gui.foreign_send != 0 && gui.foreign_send == memory.current_thread();
        if foreign {
            gui.foreign_send = 0;
        }
        (gui.wndproc_for(hwnd), sent && gui.hooks.iter().any(|h| matches!(h.kind, WH_CALLWNDPROC | WH_CALLWNDPROCRET)), foreign)
    };
    if std::env::var_os("OTW_TRACE_MSG").is_some() {
        eprintln!("[msg] send {hwnd:#x} {msg:#06x} w={wparam:#x} l={lparam:#x} proc={proc_va:x?}");
    }
    let Some(proc_va) = proc_va else { return 0 };
    if hooks {
        return send_hooked(ctx, memory, foreign, hwnd, msg, wparam, lparam, |memory| call_wndproc(ctx, memory, proc_va, hwnd, msg, wparam, lparam));
    }
    call_wndproc(ctx, memory, proc_va, hwnd, msg, wparam, lparam)
}

pub fn post(ctx: &ApiContext, hwnd: u32, msg: u32, wparam: u32, lparam: u32) {
    ctx.shared.borrow_mut().gui.posted.push_back(GuestMessage {
        hwnd,
        message: msg,
        wparam,
        lparam,
    });
    crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
}

/// The wake-up key of a thread waiting for the answer to a message it sent
/// to another thread (above every user-mode address, so no condition
/// variable of the program's own has it).
fn sent_wake_key(thread: u32) -> u32 {
    0xFFFF_0000 | (thread & 0xFFFF)
}

/// SendMessageTimeout's flags.
pub const SMTO_BLOCK: u32 = 0x0001;
pub const SMTO_ABORTIFHUNG: u32 = 0x0002;
pub const SMTO_NOTIMEOUTIFNOTHUNG: u32 = 0x0008;
pub const SMTO_ERRORONEXIT: u32 = 0x0020;

/// InSendMessageEx's flags.
pub const ISMEX_SEND: u32 = 0x1;
pub const ISMEX_NOTIFY: u32 = 0x2;
pub const ISMEX_CALLBACK: u32 = 0x4;
pub const ISMEX_REPLIED: u32 = 0x8;

const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;
const ERROR_TIMEOUT: u32 = 1460;

/// How a message sent to a window of another thread ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Crossed {
    /// The window's thread carried it out (or answered it with
    /// ReplyMessage): the result, whole.
    Answered(u64),
    /// SendMessageTimeout gave up, with this last error (None: left as it
    /// was).
    GaveUp(Option<u32>),
    /// The thread came off the CPU: the call is made again when it is
    /// back, and finds its message on its way.
    Again,
}

/// SendMessageA/W to a window of another thread: as on Windows, the window
/// procedure runs on the window's own thread, when its message loop next
/// looks for messages, while the sender waits. None when the window is the
/// caller's own (or any thread's): the caller delivers it at once.
pub fn send_across_threads(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    wide: bool,
    args: &[u32],
) -> Option<u32> {
    Some(match cross(ctx, memory, wide, args, None)? {
        // (A 64-bit procedure's result goes back whole.)
        Crossed::Answered(whole) => crate::win32::x64::give_back(ctx, whole),
        Crossed::GaveUp(_) | Crossed::Again => 0,
    })
}

/// SendMessageTimeoutA/W(window, message, wParam, lParam, flags, ms,
/// &result) to a window of another thread (#846), as measured on Windows
/// (scripts/windows-oracle/sendmsg.c, testdata/sendmsg-windows.txt): the
/// window's thread carries it out, never the sender; after `ms` (0: no
/// limit) the sender has 0 and ERROR_TIMEOUT, and the message is taken
/// back if the window's thread had not begun it (begun, it goes on, its
/// result dropped). SMTO_ABORTIFHUNG: 0 at once, the last error as it was,
/// for a thread that is not responding as the message is sent.
/// SMTO_NOTIMEOUTIFNOTHUNG: no limit while the thread responds.
/// SMTO_BLOCK: what other threads send to the sender waits meanwhile.
/// SMTO_ERRORONEXIT: 0 and ERROR_INVALID_WINDOW_HANDLE, not 1 with a
/// result of 0, when the window or its thread goes while the sender waits.
/// `*result` is 0 whenever the call fails. None when the window is the
/// caller's own: the caller delivers it at once.
pub fn send_timeout_across_threads(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32]) -> Option<u32> {
    let crossed = cross(ctx, memory, wide, &args[..4], Some((args[4], args[5])))?;
    let (value, result) = match crossed {
        Crossed::Answered(whole) => (1, whole),
        Crossed::GaveUp(error) => {
            if let Some(error) = error {
                ctx.shared.borrow_mut().last_error = error;
            }
            (0, 0)
        }
        Crossed::Again => return Some(0),
    };
    write_send_result(memory, args[6], result);
    Some(value)
}

/// SendMessageTimeout's `*lpdwResult`, a DWORD_PTR: all eight bytes of a
/// 64-bit program's (#839).
pub fn write_send_result(memory: &mut dyn GuestMemory, at: u32, result: u64) {
    if at == 0 {
        return;
    }
    if memory.ptr_size() == 8 {
        let _ = memory.write_bytes(at, &result.to_le_bytes());
    } else {
        let _ = memory.write_u32(at, result as u32);
    }
}

/// SendNotifyMessageA/W to a window of another thread (#847): the window's
/// thread carries it out when it next looks for messages, and nobody
/// waits for it. Whether it went that way (not: the caller's own window,
/// which gets it at once).
pub fn notify_across_threads(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32]) -> bool {
    let (hwnd, message, wparam, lparam) = (args[0], args[1], args[2], args[3]);
    let me = memory.current_thread();
    let Some(owner) = other_thread_of(ctx, hwnd, me) else { return false };
    let (whole_w, whole_l) = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
    {
        let mut shared = ctx.shared.borrow_mut();
        let since = shared.ticks();
        shared.gui.next_sent += 1;
        let id = shared.gui.next_sent;
        shared.gui.sent.push(crate::win32::SentMessage { id, from: me, to: owner, hwnd, message, wparam, lparam, wide, whole: (whole_w, whole_l, 0), since, notify: true, ..Default::default() });
    }
    crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
    true
}

/// The thread of `hwnd` when it is another one than `me` that still runs:
/// the thread a message for the window is sent across to.
fn other_thread_of(ctx: &ApiContext, hwnd: u32, me: u32) -> Option<u32> {
    let owner = {
        let shared = ctx.shared.borrow();
        if hwnd == 0xFFFF {
            return None;
        }
        shared.gui.window(hwnd).map(|w| w.thread).unwrap_or(0)
    };
    (owner != 0 && owner != me && !crate::win32::sync::thread_ended(ctx, owner)).then_some(owner)
}

/// The sender takes its message `id` away (its time is up, or the
/// window's thread is gone): one not begun is not delivered; one being
/// carried out goes on, told that nobody waits (ISMEX_REPLIED).
fn take_back(ctx: &ApiContext, id: u64) {
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    gui.sent.retain(|s| s.id != id);
    for receiving in gui.receiving.iter_mut().filter(|r| r.id == id) {
        receiving.flags |= ISMEX_REPLIED;
    }
}

/// A message to a window of another thread, waited for: SendMessage
/// (`limit` None) or SendMessageTimeout (its flags and milliseconds).
fn cross(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32], limit: Option<(u32, u32)>) -> Option<Crossed> {
    let (hwnd, message, wparam, lparam) = (args[0], args[1], args[2], args[3]);
    let me = memory.current_thread();
    let mine = |s: &crate::win32::SentMessage| s.from == me && s.hwnd == hwnd && s.message == message && s.callback.is_none() && !s.notify;
    let owner = match other_thread_of(ctx, hwnd, me) {
        Some(owner) => owner,
        // The call made again for a message on its way, its window or
        // the window's thread gone meanwhile.
        None => ctx.shared.borrow().gui.sent.iter().find(|s| mine(s)).map(|s| s.to)?,
    };
    let (flags, timeout) = limit.unwrap_or((0, 0));
    // A 64-bit program's parameters, whole: the window's thread hands them
    // to the procedure, long after this call's own arguments are gone.
    let (whole_w, whole_l) = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
    let hung = |ctx: &ApiContext| crate::win32::procs::own_window_hung(ctx, owner);
    loop {
        // SMTO_ERRORONEXIT: the window went with the message not begun
        // (before a thread answers 0 for the window that is no more).
        if flags & SMTO_ERRORONEXIT != 0 && !is_window(ctx, hwnd) {
            let unbegun = ctx.shared.borrow().gui.sent.iter().find(|s| mine(s) && !s.taken && s.result.is_none()).map(|s| s.id);
            if let Some(id) = unbegun {
                take_back(ctx, id);
                return Some(Crossed::GaveUp(Some(ERROR_INVALID_WINDOW_HANDLE)));
            }
        }
        // Messages other threads send to this one's windows meanwhile
        // (not with SMTO_BLOCK).
        if flags & SMTO_BLOCK == 0 {
            deliver_sent(ctx, memory);
        }
        // The call is made again after the thread came off the CPU: its
        // message is already on its way.
        let entry = ctx.shared.borrow().gui.sent.iter().find(|s| mine(s)).copied();
        let Some(entry) = entry else {
            if limit.is_some() && flags & SMTO_ABORTIFHUNG != 0 && hung(ctx) {
                return Some(Crossed::GaveUp(None));
            }
            {
                let mut shared = ctx.shared.borrow_mut();
                let since = shared.ticks();
                shared.gui.next_sent += 1;
                let id = shared.gui.next_sent;
                shared.gui.sent.push(crate::win32::SentMessage { id, from: me, to: owner, hwnd, message, wparam, lparam, wide, whole: (whole_w, whole_l, 0), since, ..Default::default() });
            }
            crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
            continue;
        };
        let waited = ctx.shared.borrow().ticks().saturating_sub(entry.since);
        if let Some(result) = entry.result {
            ctx.shared.borrow_mut().gui.sent.retain(|s| s.id != entry.id);
            // (Windows leaves ERROR_TIMEOUT behind when the answer came
            // after the time SMTO_NOTIMEOUTIFNOTHUNG let pass.)
            if timeout != 0 && waited >= u64::from(timeout) && flags & SMTO_NOTIMEOUTIFNOTHUNG != 0 {
                ctx.shared.borrow_mut().last_error = ERROR_TIMEOUT;
            }
            return Some(Crossed::Answered(if entry.whole.2 as u32 == result { entry.whole.2 } else { u64::from(result) }));
        }
        // The window's thread is gone, or the window with its message
        // not begun: nothing is left to wait for.
        let gone = crate::win32::sync::thread_ended(ctx, owner) || (!entry.taken && !is_window(ctx, hwnd));
        if gone {
            take_back(ctx, entry.id);
            return Some(if flags & SMTO_ERRORONEXIT != 0 { Crossed::GaveUp(Some(ERROR_INVALID_WINDOW_HANDLE)) } else { Crossed::Answered(0) });
        }
        // SendMessage waits for good, as Windows does (#858: sendmsg.c's
        // 7 s for a thread that did not look for 7 s); the procedure
        // never runs on the sender's thread.
        if limit.is_some() && timeout != 0 && waited >= u64::from(timeout) && (flags & SMTO_NOTIMEOUTIFNOTHUNG == 0 || hung(ctx)) {
            take_back(ctx, entry.id);
            return Some(Crossed::GaveUp(Some(ERROR_TIMEOUT)));
        }
        // The process is ending (ended from outside while its thread
        // waits here, #858): no wait holds from now on, so the call gives
        // way instead of going round for good with the process's lock.
        if memory.stopping() {
            take_back(ctx, entry.id);
            return Some(Crossed::Answered(0));
        }
        let nap = if limit.is_some() && timeout != 0 { u64::from(timeout).saturating_sub(waited).clamp(1, 20) as u32 } else { 20 };
        if crate::win32::sync::nap(ctx, memory, sent_wake_key(me), nap) == crate::win32::sync::Nap::OffCpu {
            return Some(Crossed::Again);
        }
    }
}

/// InSendMessageEx: how the message this thread is carrying out came from
/// another thread or process (#847), as measured on Windows (sendmsg.c):
/// ISMEX_SEND (SendMessage, SendMessageTimeout), ISMEX_NOTIFY
/// (SendNotifyMessage) or ISMEX_CALLBACK (SendMessageCallback), with
/// ISMEX_REPLIED once the sender has its result (ReplyMessage) or stopped
/// waiting; 0 (ISMEX_NOSEND) otherwise. What the procedure sends to its
/// own thread's windows, and the posted messages it dispatches meanwhile,
/// see the same answer.
pub fn in_send_message_ex(ctx: &ApiContext, thread: u32) -> u32 {
    let receiving = ctx.shared.borrow().gui.receiving.iter().rev().find(|r| r.thread == thread).copied();
    match receiving {
        // Another process's sender that stopped waiting (#857).
        Some(r) if r.remote != 0 && r.flags & (ISMEX_REPLIED | ISMEX_NOTIFY) == 0 && crate::win32::xmsg::sender_gave_up(r.remote) => r.flags | ISMEX_REPLIED,
        Some(r) => r.flags,
        None => 0,
    }
}

/// ReplyMessage(result) (#847): the thread that sent the message this one
/// is carrying out has `result` now, and goes on, while the procedure
/// does too (its own return value is then dropped). TRUE for a message of
/// another thread or process answered so; FALSE for one answered already
/// (or whose sender stopped waiting) and outside any such message. A
/// SendNotifyMessage one has nobody to answer: TRUE each time, as Windows
/// says.
pub fn reply_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, result: u64) -> u32 {
    let me = memory.current_thread();
    let (receiving, sender) = {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        let Some(receiving) = gui.receiving.iter_mut().rev().find(|r| r.thread == me) else { return 0 };
        if receiving.flags & ISMEX_NOTIFY != 0 {
            return 1;
        }
        if receiving.flags & ISMEX_REPLIED != 0 {
            return 0;
        }
        // Another process's sender stopped waiting (#857).
        if receiving.remote != 0 && crate::win32::xmsg::sender_gave_up(receiving.remote) {
            return 0;
        }
        receiving.flags |= ISMEX_REPLIED;
        let receiving = *receiving;
        let slot = gui.sent.iter_mut().find(|s| s.id == receiving.id && receiving.remote == 0);
        let sender = slot.map(|slot| {
            slot.result = Some(result as u32);
            slot.whole.2 = result;
            (slot.from, slot.callback.is_some())
        });
        (receiving, sender)
    };
    if receiving.remote != 0 {
        crate::win32::xmsg::reply_now(ctx, receiving.remote, result);
    }
    if let Some((from, callback)) = sender {
        crate::win32::sync::wake(ctx, sent_wake_key(from), true);
        if callback {
            crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
        }
    }
    1
}

/// Deliver the messages other threads sent to this thread's windows, and
/// hand each sender its result. Returns whether any was delivered.
pub fn deliver_sent(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let me = memory.current_thread();
    // The low-level hooks other threads' (and processes') input waits
    // for, called as a sent message is (#803).
    let mut delivered = crate::win32::llhook::serve(ctx, memory);
    // What other processes sent this one's windows.
    crate::win32::xmsg::take(ctx);
    loop {
        let entry = {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            let Some(index) = (0..gui.sent.len()).find(|&i| {
                let s = gui.sent[i];
                !s.taken && gui.window(s.hwnd).is_none_or(|w| w.thread == me)
            }) else {
                return delivered;
            };
            let entry = if gui.sent[index].remote != 0 {
                gui.sent.remove(index)
            } else {
                gui.sent[index].taken = true;
                gui.sent[index]
            };
            // What InSendMessageEx tells the procedure, and ReplyMessage
            // answers (#847).
            let flags = if entry.notify {
                ISMEX_NOTIFY
            } else if entry.callback.is_some() {
                ISMEX_CALLBACK
            } else {
                ISMEX_SEND
            };
            gui.receiving.push(crate::win32::Receiving { thread: me, id: if entry.remote != 0 { 0 } else { entry.id }, remote: entry.remote, flags });
            entry
        };
        let done = |ctx: &ApiContext| {
            let receiving = &mut ctx.shared.borrow_mut().gui.receiving;
            if let Some(index) = receiving.iter().rposition(|r| r.thread == me && r.remote == entry.remote && (entry.remote != 0 || r.id == entry.id)) {
                receiving.remove(index);
            }
        };
        if entry.remote != 0 {
            // Its sender gave up on it before it was begun (#846).
            if crate::win32::xmsg::given_up(ctx, entry.remote) {
                done(ctx);
                continue;
            }
            // From another process: its data copied in, its answer sent back.
            let name = if entry.wide { "SendMessageW" } else { "SendMessageA" };
            crate::win32::xmsg::deliver(ctx, memory, entry.remote, entry.message, entry.lparam, &mut |ctx, memory, lparam| {
                if !is_window(ctx, entry.hwnd) {
                    // (A window that went with the message waiting: its
                    // sender is told that nothing answers, #857.)
                    return if crate::win32::dragdrop::is_drag_message(entry.message) { Some(u64::from(crate::win32::dragdrop::NO_TARGET)) } else { None };
                }
                // A drag over this program's window (another program's
                // DoDragDrop, the shell's files): its drop target runs.
                if crate::win32::dragdrop::is_drag_message(entry.message) {
                    return Some(u64::from(crate::win32::dragdrop::serve(ctx, memory, entry.hwnd, entry.message, entry.wparam, lparam)));
                }
                let args = [entry.hwnd, entry.message, entry.wparam, lparam];
                ctx.shared.borrow_mut().gui.foreign_send = me;
                // (A 64-bit sender's wParam and lParam whole; lParam
                // unless it now points to what was copied in. #857)
                let whole_l = if lparam == entry.lparam { entry.whole.1 } else { u64::from(lparam) };
                let relayed = [u64::from(entry.hwnd), u64::from(entry.message), entry.whole.0, whole_l];
                let result = crate::win32::x64::with_whole(ctx, &relayed, || {
                    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", ImportName::named(name), &args, 0).map(|o| o.value).unwrap_or(0)
                });
                ctx.shared.borrow_mut().gui.foreign_send = 0;
                Some(if ctx.shared.borrow().x64 { crate::win32::x64::result_whole(ctx, result) } else { u64::from(result) })
            });
            done(ctx);
            delivered = true;
            continue;
        }
        let result = if is_window(ctx, entry.hwnd) {
            let name = if entry.wide { "SendMessageW" } else { "SendMessageA" };
            let args = [entry.hwnd, entry.message, entry.wparam, entry.lparam];
            ctx.shared.borrow_mut().gui.foreign_send = me;
            // (As the sender's call in progress would relay them: a 64-bit
            // program's parameters reach the procedure and the hooks whole.)
            let relayed = [u64::from(entry.hwnd), u64::from(entry.message), entry.whole.0, entry.whole.1];
            let result = crate::win32::x64::with_whole(ctx, &relayed, || {
                crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", ImportName::named(name), &args, 0).map(|o| o.value).unwrap_or(0)
            });
            ctx.shared.borrow_mut().gui.foreign_send = 0;
            result
        } else {
            0
        };
        // What a 64-bit procedure answered, whole.
        let whole = if ctx.shared.borrow().x64 { crate::win32::x64::result_whole(ctx, result) } else { u64::from(result) };
        done(ctx);
        // Its parent's thread ended (#856): WM_NCDESTROY was all it got.
        if entry.destroys {
            destroy_window_record(ctx, entry.hwnd);
        }
        // The sender has the procedure's result, unless ReplyMessage gave
        // it one already (#847), nobody waits for one (SendNotifyMessage)
        // or the sender took its message back (#846).
        let waiting = {
            let mut shared = ctx.shared.borrow_mut();
            let sent = &mut shared.gui.sent;
            match sent.iter().position(|s| s.id == entry.id && s.remote == 0) {
                Some(index) if sent[index].notify => {
                    sent.remove(index);
                    false
                }
                Some(index) => {
                    if sent[index].result.is_none() {
                        sent[index].result = Some(result);
                        sent[index].whole.2 = whole;
                    }
                    true
                }
                None => false,
            }
        };
        if waiting {
            crate::win32::sync::wake(ctx, sent_wake_key(entry.from), true);
            if entry.callback.is_some() {
                // The sender is called back when it next looks for messages.
                crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
            }
        }
        delivered = true;
    }
}

/// HWND_BROADCAST.
const HWND_BROADCAST: u32 = 0xFFFF;

/// SendMessageCallback(hwnd, msg, wParam, lParam, callback, data) (#309):
/// the message is sent without waiting for it, and `callback(hwnd, msg,
/// data, result)` is called with its result. As on Windows, a window of the
/// caller's own thread gets it at once and the callback follows at once; a
/// window of another thread gets it when that thread next looks for
/// messages, and the caller is called back when it next does
/// (GetMessage, PeekMessage). (HWND_BROADCAST: `broadcast`, a call back
/// for each window.)
pub fn send_message_callback(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32]) -> u32 {
    let (hwnd, message, wparam, lparam, callback) = (args[0], args[1], args[2], args[3], args[4]);
    // A 64-bit program's data, whole (#283).
    let data = crate::win32::x64::whole(ctx, args[5]);
    let targets: Vec<u32> = if is_window(ctx, hwnd) {
        vec![hwnd]
    } else if let Some(sent) = crate::win32::xmsg::other_process(ctx, hwnd).and_then(|pid| crate::win32::xmsg::send_callback(ctx, memory, pid, wide, [hwnd, message, wparam, lparam])) {
        // Another process's window (#857): its thread carries the message
        // out (ISMEX_CALLBACK there), and the callback gets the result
        // when this thread next looks for messages (`send_callbacks`).
        let mut shared = ctx.shared.borrow_mut();
        let since = shared.ticks();
        shared.gui.next_sent += 1;
        let id = shared.gui.next_sent;
        let from = memory.current_thread();
        shared.gui.sent.push(crate::win32::SentMessage { id, from, to: 0, hwnd, message, wparam, lparam, wide, taken: true, since, remote: sent, callback: Some((callback, data)), ..Default::default() });
        return 1;
    } else {
        ctx.shared.borrow_mut().last_error = 1400; // ERROR_INVALID_WINDOW_HANDLE
        return 0;
    };
    let me = memory.current_thread();
    let (whole_w, whole_l) = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
    for target in targets {
        let owner = ctx.shared.borrow().gui.window(target).map_or(0, |w| w.thread);
        if owner != 0 && owner != me && !crate::win32::sync::thread_ended(ctx, owner) {
            let mut shared = ctx.shared.borrow_mut();
            let since = shared.ticks();
            shared.gui.next_sent += 1;
            let id = shared.gui.next_sent;
            shared.gui.sent.push(crate::win32::SentMessage {
                id,
                notify: false,
                to: owner,
                from: me,
                hwnd: target,
                message,
                wparam,
                lparam,
                wide,
                taken: false,
                result: None,
                whole: (whole_w, whole_l, 0),
                since,
                remote: 0,
                callback: Some((callback, data)),
                destroys: false,
            });
            drop(shared);
            crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
            continue;
        }
        let name = if wide { "SendMessageW" } else { "SendMessageA" };
        let result = crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", ImportName::named(name), &[target, message, wparam, lparam], 0)
            .map_or(0, |o| o.value);
        let result = crate::win32::x64::result_whole(ctx, result);
        call_send_callback(memory, callback, target, message, data, result);
    }
    1
}

/// HWND_BROADCAST, or (HWND)-1, which Windows takes for it (#871).
pub fn is_broadcast(hwnd: u32) -> bool {
    hwnd == HWND_BROADCAST || hwnd == u32::MAX
}

/// This process's windows a broadcast reaches (#871), the topmost first,
/// as measured on Windows (scripts/windows-oracle/sendmsg.c `broadcast`,
/// testdata/sendmsg-broadcast-windows.txt): every top-level window, shown
/// or not, enabled or not, the popups other windows own too; no child
/// window and no message-only one. A posted broadcast (`posted`) passes
/// over the windows another window owns.
pub fn broadcast_windows(gui: &GuiState, posted: bool) -> Vec<u32> {
    gui.windows.iter().rev().filter(|w| (w.parent == 0 || w.style & WS_CHILD == 0) && w.owner != HWND_MESSAGE && !(posted && w.owner != 0)).map(|w| w.hwnd).collect()
}

/// Every window a sent broadcast of this process goes to, with its
/// process (0: this one): the other processes' it may reach, the newest
/// first, then its own, the topmost first.
fn broadcast_targets(ctx: &ApiContext) -> std::collections::VecDeque<(u32, u32)> {
    let me = ctx.shared.borrow().pid;
    let mut targets: std::collections::VecDeque<(u32, u32)> = crate::win32::xmsg::broadcast_reach(me).into_iter().collect();
    targets.extend(broadcast_windows(&ctx.shared.borrow().gui, false).into_iter().map(|hwnd| (hwnd, 0)));
    targets
}

/// A program's SendMessage, SendMessageTimeout, SendNotifyMessage or
/// SendMessageCallback to HWND_BROADCAST (#871), as measured on Windows
/// (sendmsg.c `broadcast`): the message goes to every top-level window
/// (`broadcast_windows`), each one's procedure run by the window's own
/// thread, once.
///
/// - SendMessage waits for one window after another, however long each
///   takes (also one whose thread is not responding), and returns 1.
/// - SendMessageTimeout gives each window the time limit and the flags
///   anew (seven windows of a thread that does not look for 300 ms each:
///   2.1 s; with SMTO_ABORTIFHUNG a thread that is not responding costs
///   nothing); a window that did not answer in time does not get the
///   message later. It returns 1 whatever the windows did; `*lpdwResult`
///   is what the last window answered (0 when that one did not).
/// - SendNotifyMessage and SendMessageCallback do not wait: the calling
///   thread's own windows get the message before the call returns (the
///   callback too), the others when their threads next look; the callback
///   is called once for each window that answered.
///
/// All four leave a last error of 0. (PostMessage to HWND_BROADCAST goes
/// through the queues, to the windows no window owns, and leaves the last
/// error alone: the call's own handler and `xmsg::post`.) None: not such
/// a call.
pub fn broadcast(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<crate::win32::ApiOutcome> {
    let (call, count) = match name {
        "SendMessageA" | "SendMessageW" => (0, 4),
        "SendMessageTimeoutA" | "SendMessageTimeoutW" => (1, 7),
        "SendNotifyMessageA" | "SendNotifyMessageW" => (2, 4),
        "SendMessageCallbackA" | "SendMessageCallbackW" => (3, 6),
        _ => return None,
    };
    if args.len() < count || !is_broadcast(args[0]) {
        return None;
    }
    let wide = name.ends_with('W');
    let done = match call {
        0 => broadcast_waited(ctx, memory, wide, &args[..4], None).is_some(),
        1 => match broadcast_waited(ctx, memory, wide, &args[..4], Some((args[4], args[5]))) {
            Some(result) => {
                write_send_result(memory, args[6], result);
                true
            }
            None => false,
        },
        2 => {
            broadcast_unwaited(ctx, memory, wide, &args[..4], None);
            true
        }
        _ => {
            broadcast_unwaited(ctx, memory, wide, &args[..4], Some((args[4], args[5])));
            true
        }
    };
    // (Not done: the thread came off the CPU, and makes the call again.)
    if done {
        ctx.shared.borrow_mut().last_error = 0;
    }
    Some(crate::win32::ApiOutcome::new(u32::from(done), count))
}

/// A message to a window of the calling thread, carried out at once: the
/// procedure's result, whole.
fn send_to_own(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, one: [u32; 4], whole: (u64, u64)) -> u64 {
    let name = if wide { "SendMessageW" } else { "SendMessageA" };
    let relayed = [u64::from(one[0]), u64::from(one[1]), whole.0, whole.1];
    let result = crate::win32::x64::with_whole(ctx, &relayed, || {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", ImportName::named(name), &one, 0).map_or(0, |o| o.value)
    });
    if ctx.shared.borrow().x64 {
        crate::win32::x64::result_whole(ctx, result)
    } else {
        u64::from(result)
    }
}

/// SendMessage (`limit` None) or SendMessageTimeout (its flags and
/// milliseconds) to HWND_BROADCAST: one window after another, each waited
/// for as a message to that window alone is. What the last one answered;
/// None while the thread is off the CPU (the call is made again, and goes
/// on with the window it was waiting for).
fn broadcast_waited(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32], limit: Option<(u32, u32)>) -> Option<u64> {
    let (message, wparam, lparam) = (args[1], args[2], args[3]);
    let me = memory.current_thread();
    let whole = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
    if !ctx.shared.borrow().gui.broadcasts.iter().any(|b| b.thread == me && b.message == message) {
        let targets = broadcast_targets(ctx);
        ctx.shared.borrow_mut().gui.broadcasts.push(crate::win32::Broadcast { thread: me, message, targets, result: 0 });
    }
    loop {
        let next = ctx.shared.borrow().gui.broadcasts.iter().find(|b| b.thread == me && b.message == message).and_then(|b| b.targets.front().copied());
        let Some((hwnd, pid)) = next else { break };
        let one = [hwnd, message, wparam, lparam];
        let answer = if pid != 0 {
            let (flags, timeout) = limit.unwrap_or((0, 0));
            broadcast_to_process(ctx, memory, pid, wide, one, flags, timeout)?
        } else {
            match cross(ctx, memory, wide, &one, limit) {
                Some(Crossed::Again) => return None,
                Some(Crossed::Answered(whole)) => whole,
                Some(Crossed::GaveUp(_)) => 0,
                // The calling thread's own window.
                None if is_window(ctx, hwnd) => send_to_own(ctx, memory, wide, one, whole),
                None => 0,
            }
        };
        let mut shared = ctx.shared.borrow_mut();
        if let Some(broadcast) = shared.gui.broadcasts.iter_mut().find(|b| b.thread == me && b.message == message) {
            broadcast.targets.pop_front();
            broadcast.result = answer;
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    let broadcasts = &mut shared.gui.broadcasts;
    let index = broadcasts.iter().position(|b| b.thread == me && b.message == message)?;
    Some(broadcasts.remove(index).result)
}

/// A broadcast's message to the window `one[0]` of process `pid`, waited
/// for: its answer (0: none in time, or no such window any more); None
/// while the thread is off the CPU.
fn broadcast_to_process(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, wide: bool, one: [u32; 4], flags: u32, timeout: u32) -> Option<u64> {
    use crate::win32::xmsg::Sent;
    // (The time that ran out is not the call's last error.)
    let error = ctx.shared.borrow().last_error;
    let answer = {
            match crate::win32::xmsg::send_with(ctx, memory, pid, wide, one, flags, Some(timeout).filter(|&ms| ms != 0), None) {
                Sent::Again => return None,
                Sent::Answered(whole) => whole,
                // (With SMTO_ABORTIFHUNG a thread that is not responding
                // is passed over.)
                Sent::NoWindow | Sent::Gone | Sent::TimedOut | Sent::Hung => 0,
            }
    };
    ctx.shared.borrow_mut().last_error = error;
    Some(answer)
}

/// SendNotifyMessage (`callback` None) or SendMessageCallback (its
/// callback and data, as the call gave them) to HWND_BROADCAST: nobody
/// waits for any window.
fn broadcast_unwaited(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32], callback: Option<(u32, u32)>) {
    let (message, wparam, lparam) = (args[1], args[2], args[3]);
    let whole = crate::win32::x64::relayed_params(ctx, message, wparam, lparam);
    let from = memory.current_thread();
    match callback {
        // The other processes' windows, as each process takes it in.
        None => {
            let _ = crate::win32::xmsg::post(ctx, memory, None, crate::win32::xmsg::Kind::Notify, wide, [HWND_BROADCAST, message, wparam, lparam]);
        }
        // Each of them by itself: its answer is the callback's.
        Some((callback, data)) => {
            let data = crate::win32::x64::whole(ctx, data);
            let me = ctx.shared.borrow().pid;
            for (hwnd, pid) in crate::win32::xmsg::broadcast_reach(me) {
                let Some(sent) = crate::win32::xmsg::send_callback(ctx, memory, pid, wide, [hwnd, message, wparam, lparam]) else { continue };
                let mut shared = ctx.shared.borrow_mut();
                let since = shared.ticks();
                shared.gui.next_sent += 1;
                let id = shared.gui.next_sent;
                shared.gui.sent.push(crate::win32::SentMessage { id, from, to: 0, hwnd, message, wparam, lparam, wide, taken: true, since, remote: sent, callback: Some((callback, data)), ..Default::default() });
            }
        }
    }
    let own = broadcast_windows(&ctx.shared.borrow().gui, false);
    for hwnd in own {
        if !is_window(ctx, hwnd) {
            continue;
        }
        let one = [hwnd, message, wparam, lparam];
        match callback {
            None => {
                if !notify_across_threads(ctx, memory, wide, &one) {
                    send_to_own(ctx, memory, wide, one, whole);
                }
            }
            Some((callback, data)) => {
                send_message_callback(ctx, memory, wide, &[hwnd, message, wparam, lparam, callback, data]);
            }
        }
    }
}

/// A SENDASYNCPROC: `(hwnd, msg, data, result)`.
fn call_send_callback(memory: &mut dyn GuestMemory, callback: u32, hwnd: u32, message: u32, data: u64, result: u64) {
    if callback != 0 {
        let _ = memory.call_guest_wide(callback, &[u64::from(hwnd), u64::from(message), data, result]);
    }
}

/// Call back for the messages this thread sent with SendMessageCallback
/// that other threads have answered. Returns whether any was called.
pub fn send_callbacks(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let me = memory.current_thread();
    let mut called = false;
    // The answers of other processes' windows (#857); one whose window
    // or process went calls nobody back.
    let afar: Vec<(u64, u32)> = ctx.shared.borrow().gui.sent.iter().filter(|s| s.from == me && s.callback.is_some() && s.remote != 0 && s.result.is_none()).map(|s| (s.remote, s.hwnd)).collect();
    for (remote, hwnd) in afar {
        let reply = crate::win32::xmsg::take_answer(remote);
        let lost = reply.as_ref().map_or_else(|| crate::win32::kobj::window_process(hwnd).is_none_or(|pid| !crate::win32::xmsg::answers(pid)), |r| r.gone);
        let mut shared = ctx.shared.borrow_mut();
        let sent = &mut shared.gui.sent;
        if lost {
            sent.retain(|s| !(s.from == me && s.remote == remote));
        } else if let (Some(reply), Some(slot)) = (reply, sent.iter_mut().find(|s| s.from == me && s.remote == remote)) {
            slot.result = Some(reply.result);
            slot.whole.2 = u64::from(reply.high) << 32 | u64::from(reply.result);
        }
    }
    loop {
        let answered = {
            let mut shared = ctx.shared.borrow_mut();
            let sent = &mut shared.gui.sent;
            let index = sent.iter().position(|s| s.from == me && s.callback.is_some() && s.result.is_some());
            index.map(|index| sent.remove(index))
        };
        let Some(entry) = answered else { return called };
        let (callback, data) = entry.callback.unwrap_or_default();
        call_send_callback(memory, callback, entry.hwnd, entry.message, data, entry.whole.2);
        called = true;
    }
}

/// WH_GETMESSAGE: the message GetMessage or PeekMessage is about to return
/// (written at `msg`) goes to the thread's hooks first, with whether it is
/// taken off the queue (PM_REMOVE). Qt's event dispatcher has one: it is
/// where it lets itself be woken for posted events again (#126).
/// A message taken off the queue also gives the thread its extra
/// information (GetMessageExtraInfo), as on Windows.
fn get_message_hooks(ctx: &ApiContext, memory: &mut dyn GuestMemory, msg: u32, remove: bool) {
    if remove {
        crate::win32::nt6::message_taken(ctx, memory.current_thread());
    }
    if ctx.shared.borrow().gui.hooks.iter().any(|h| h.kind == WH_GETMESSAGE) {
        let _ = call_hooks(ctx, memory, WH_GETMESSAGE, 0, u32::from(remove), msg);
    }
}

const WH_GETMESSAGE: i32 = 3;

/// The most extra bytes OTW keeps for a window class.
const MAX_CLASS_EXTRA: u32 = 0x1000;

/// Read, and with `new` replace, `width` bytes (4 or 8) of the extra bytes
/// of `hwnd`'s class at byte offset `index` (#308): the previous value. None
/// for no such window (ERROR_INVALID_WINDOW_HANDLE) or bytes past the
/// class's `cbClsExtra` (ERROR_INVALID_INDEX), as Windows fails then.
pub fn class_extra(ctx: &ApiContext, hwnd: u32, index: u32, width: usize, new: Option<u64>) -> Option<u64> {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let Some(name) = shared.gui.window(hwnd).map(|w| w.class.clone()) else {
        shared.last_error = 1400;
        return None;
    };
    let at = index as usize;
    let slot = shared.gui.classes.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&name)).and_then(|c| c.extra.get_mut(at..at + width));
    let Some(slot) = slot else {
        shared.last_error = 1413;
        return None;
    };
    let mut bytes = [0u8; 8];
    bytes[..width].copy_from_slice(slot);
    if let Some(new) = new {
        slot.copy_from_slice(&new.to_le_bytes()[..width]);
    }
    Some(u64::from_le_bytes(bytes))
}

/// Whether the calling thread has a hook of `kind` (its own or one for
/// every thread): a cheap look before a hook's structure is made (#793).
pub fn hooked(ctx: &ApiContext, memory: &dyn GuestMemory, kind: i32) -> bool {
    let shared = ctx.shared.borrow();
    let hooks = &shared.gui.hooks;
    !hooks.is_empty() && {
        let thread = memory.current_thread();
        hooks.iter().any(|h| h.kind == kind && h.proc_va != 0 && (h.thread == 0 || h.thread == thread))
    }
}

/// How deep hooks may be called inside each other on a thread (Windows
/// stops somewhere about there; Wine at 25).
const HOOK_DEPTH: usize = 25;

/// Call the hook chain of `kind` starting after `after` (0 = from the top).
/// Each hook gets its structures in its own form (#793): a Unicode one
/// (SetWindowsHookExW) a CBT_CREATEWNDW and a message's text in UTF-16, an
/// ANSI one the ANSI form with a W caller's text as its best fit (#788).
#[allow(clippy::too_many_arguments)]
fn call_hooks_from(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    kind: i32,
    after: u32,
    code: u32,
    wparam: u32,
    lparam: u32,
) -> Option<u32> {
    let thread = memory.current_thread();
    let hook = {
        let shared = ctx.shared.borrow();
        if shared.gui.running_hooks.iter().filter(|r| r.thread == thread).count() >= HOOK_DEPTH {
            return None;
        }
        // A hook set for one thread sees only that thread's calls; one
        // unhooked while it runs (no procedure) is passed over. A
        // low-level one is called on the thread that set it (#803).
        let low_level = matches!(kind, crate::win32::llhook::WH_KEYBOARD_LL | crate::win32::llhook::WH_MOUSE_LL);
        let hooks: Vec<GuestHook> = shared
            .gui
            .hooks
            .iter()
            .rev()
            .filter(|h| h.kind == kind && if low_level { h.owner == thread } else { h.thread == 0 || h.thread == thread })
            .copied()
            .collect();
        let start = if after == 0 {
            0
        } else {
            hooks
                .iter()
                .position(|h| h.handle == after)
                .map(|p| p + 1)
                .unwrap_or(hooks.len())
        };
        hooks[start..].iter().find(|h| h.proc_va != 0).copied()
    };
    let hook = hook?;
    let unicode = crate::win32::unicode::is_unicode_proc(ctx, hook.proc_va);
    if std::env::var_os("OTW_TRACE_HOOKS").is_some() {
        eprintln!("[hook] call {kind} {} code={code} w={wparam:#x} l={lparam:#x} proc={:#x}", if unicode { "W" } else { "A" }, hook.proc_va);
    }
    let running = crate::win32::RunningHook { thread, handle: hook.handle, kind, handed: lparam, original: lparam };
    ctx.shared.borrow_mut().gui.running_hooks.push(running);
    let call = |memory: &mut dyn GuestMemory, lparam: u32| {
        if lparam != running.original {
            if let Some(entry) = ctx.shared.borrow_mut().gui.running_hooks.iter_mut().rev().find(|r| r.thread == thread && r.handle == hook.handle) {
                entry.handed = lparam;
            }
        }
        if ctx.shared.borrow().x64 {
            return crate::win32::x64::call_hook(ctx, memory, hook.proc_va, kind, code, wparam, lparam);
        }
        memory.call_guest(hook.proc_va, &[code, wparam, lparam])
    };
    let result = if kind == WH_CBT && code == HCBT_CREATEWND && lparam != 0 {
        if unicode {
            crate::win32::unicode::with_wide_create(ctx, memory, lparam, call)
        } else {
            // An ANSI hook gets a W caller's window name in its best fit
            // (#788): CBT_CREATEWND's lpcs.
            let cs = crate::win32::x64::View::new(memory, &crate::win32::x64::CBT_CREATEWND, lparam).get32(memory, 0);
            crate::win32::unicode::with_program_names(ctx, memory, cs, |memory| call(memory, lparam))
        }
    } else if matches!(kind, WH_CALLWNDPROC | WH_CALLWNDPROCRET) && lparam != 0 {
        message_hook(ctx, memory, unicode, kind == WH_CALLWNDPROCRET, lparam, call)
    } else {
        call(memory, lparam)
    };
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    if let Some(index) = gui.running_hooks.iter().rposition(|r| r.thread == thread && r.handle == hook.handle) {
        gui.running_hooks.remove(index);
    }
    // Unhooked while it ran: gone once no thread is in it.
    if !gui.running_hooks.iter().any(|r| r.handle == hook.handle) {
        gui.hooks.retain(|h| h.handle != hook.handle || h.proc_va != 0);
    }
    result
}

/// Call the hook chain of `kind` from the top.
pub(crate) fn call_hooks(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: i32, code: u32, wparam: u32, lparam: u32) -> Option<u32> {
    call_hooks_from(ctx, memory, kind, 0, code, wparam, lparam)
}

/// A WH_CALLWNDPROC(RET) hook's call with the CWPSTRUCT (CWPRETSTRUCT
/// when `done`) at `cwp`, in the process's layout: handed as it is when
/// the hook's form of the message is the same, else a copy with the
/// message's text converted (`unicode::hook_message`).
fn message_hook(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    unicode: bool,
    done: bool,
    cwp: u32,
    call: impl FnOnce(&mut dyn GuestMemory, u32) -> Option<u32>,
) -> Option<u32> {
    let layout = if done { crate::win32::x64::CWPRETSTRUCT } else { crate::win32::x64::CWPSTRUCT };
    let first = usize::from(done);
    let view = crate::win32::x64::View::new(memory, &layout, cwp);
    let (lparam, wparam, msg, hwnd) =
        (view.get32(memory, first), view.get32(memory, first + 1), view.get32(memory, first + 2), view.get32(memory, first + 3));
    let mut result = None;
    let mut call = Some(call);
    crate::win32::unicode::hook_message(ctx, memory, unicode, done, hwnd, msg, wparam, lparam, |memory, w, l| {
        let call = call.take().expect("called once");
        if (w, l) == (wparam, lparam) {
            result = call(memory, cwp);
            return 0;
        }
        let size = layout.size(memory.ptr_size() == 8);
        let copy = scratch(ctx, size);
        if copy == 0 {
            result = call(memory, cwp);
            return 0;
        }
        let bytes = memory.read_bytes(cwp, size as usize).unwrap_or_else(|| vec![0; size as usize]);
        let _ = memory.write_bytes(copy, &bytes);
        let copied = crate::win32::x64::View::new(memory, &layout, copy);
        if l != lparam {
            copied.set(memory, first, l);
        }
        if w != wparam {
            copied.set(memory, first + 1, w);
        }
        result = call(memory, copy);
        free_scratch(ctx, copy);
        0
    });
    result
}

/// WH_CALLWNDPROC and WH_CALLWNDPROCRET hooks around a message sent to
/// `hwnd`'s procedure (`deliver`) (#793): a CWPSTRUCT before and a
/// CWPRETSTRUCT with the result after, for each SendMessage, OTW's own
/// included, and not for a message dispatched from the queue. 64-bit
/// values whole. The hooks' wParam is 1 for a message another thread
/// sent (`foreign`) and 0 for the thread's own: the opposite of what
/// Microsoft's documentation says, as measured on Windows Server 2025
/// and 2022 (WCTOMB.EXE's cwp-sent-here and cwp-other-thread-wparam,
/// windows-oracle runs 50305170450 and 50307884638; #825).
#[allow(clippy::too_many_arguments)]
fn send_hooked(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    foreign: bool,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
    deliver: impl FnOnce(&mut dyn GuestMemory) -> u32,
) -> u32 {
    let (whole_w, whole_l) = crate::win32::x64::message_params(ctx, hwnd, msg, wparam, lparam);
    let before = hooked(ctx, memory, WH_CALLWNDPROC);
    if before {
        let cwp = scratch(ctx, 64);
        if cwp != 0 {
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::CWPSTRUCT, cwp);
            view.set_wide(memory, 0, whole_l);
            view.set_wide(memory, 1, whole_w);
            view.set(memory, 2, msg);
            view.set(memory, 3, hwnd);
            call_hooks(ctx, memory, WH_CALLWNDPROC, HC_ACTION, u32::from(foreign), cwp);
            free_scratch(ctx, cwp);
        }
    }
    let result = deliver(memory);
    if hooked(ctx, memory, WH_CALLWNDPROCRET) {
        let ret = scratch(ctx, 64);
        if ret != 0 {
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::CWPRETSTRUCT, ret);
            view.set_wide(memory, 0, crate::win32::x64::whole(ctx, result));
            view.set_wide(memory, 1, whole_l);
            view.set_wide(memory, 2, whole_w);
            view.set(memory, 3, msg);
            view.set(memory, 4, hwnd);
            call_hooks(ctx, memory, WH_CALLWNDPROCRET, HC_ACTION, u32::from(foreign), ret);
            free_scratch(ctx, ret);
        }
    }
    result
}

/// Why SetWindowsHookEx refuses a hook of `kind` with procedure `proc`
/// for `thread` (0: every thread) with `module`, called on thread
/// `current`: the error, as Windows gives it (Server 2025
/// 10.0.26100.34034: WCTOMB.EXE in the windows-oracle runs 50307884638
/// and 50309333321, #825, and scripts/windows-oracle/hookmod.c with its
/// hook DLL in runs 50318464717 and 50319092095, 64-bit and 32-bit, #835;
/// each kind of hook from WH_MSGFILTER to WH_MOUSE_LL but the journal
/// ones). The first that holds:
/// - a module handle that is no loaded module's (one loaded as a data
///   file, a number): ERROR_MOD_NOT_FOUND, whatever the rest;
/// - a kind there is not (below WH_MSGFILTER, above WH_MOUSE_LL; 8 is
///   taken): ERROR_INVALID_HOOK_FILTER (measured only against the
///   module's error, which comes first);
/// - a thread there is not: ERROR_INVALID_PARAMETER;
/// - no procedure: ERROR_INVALID_FILTER_PROC;
/// - for one thread (the calling one or another), WH_SYSMSGFILTER and
///   the low-level ones, which are for every thread only:
///   ERROR_GLOBAL_ONLY_HOOK; the others are made with any module or none;
/// - for every thread, any other kind than the low-level ones (called in
///   the thread that set them) with no module or with the program's own
///   EXE: ERROR_HOOK_NEEDS_HMOD. Its procedure is to run in other
///   programs, so its module must be a DLL: any loaded one is taken (the
///   hook DLL, USER32), wherever the procedure is. The program's EXE is
///   refused however it is linked (with relocations or at a fixed base).
fn hook_refused(ctx: &ApiContext, kind: i32, proc: u32, module: u32, thread: u32, current: u32) -> Option<u32> {
    const WH_SYSMSGFILTER: i32 = 6;
    const ERROR_INVALID_PARAMETER: u32 = 87;
    const ERROR_MOD_NOT_FOUND: u32 = 126;
    const ERROR_INVALID_HOOK_FILTER: u32 = 1426;
    const ERROR_INVALID_FILTER_PROC: u32 = 1427;
    const ERROR_HOOK_NEEDS_HMOD: u32 = 1428;
    const ERROR_GLOBAL_ONLY_HOOK: u32 = 1429;
    let low_level = matches!(kind, crate::win32::llhook::WH_KEYBOARD_LL | crate::win32::llhook::WH_MOUSE_LL);
    let own_exe = module != 0 && module == ctx.image_base;
    let loaded = own_exe
        || ctx.modules.borrow().iter().any(|m| m.image_base == module)
        || crate::win32::kernel32::process_module_name(ctx, module).is_some();
    if module != 0 && !loaded {
        return Some(ERROR_MOD_NOT_FOUND);
    }
    if !(-1..=crate::win32::llhook::WH_MOUSE_LL).contains(&kind) {
        return Some(ERROR_INVALID_HOOK_FILTER);
    }
    if no_such_thread(ctx, thread, current) {
        return Some(ERROR_INVALID_PARAMETER);
    }
    if proc == 0 {
        return Some(ERROR_INVALID_FILTER_PROC);
    }
    if thread != 0 {
        return (low_level || kind == WH_SYSMSGFILTER).then_some(ERROR_GLOBAL_ONLY_HOOK);
    }
    (!low_level && (module == 0 || own_exe)).then_some(ERROR_HOOK_NEEDS_HMOD)
}

/// Whether `thread` names no thread that runs (#873): one that ended, or
/// an id no thread ever had (0 is the calling thread, `current`). What
/// the calls that take a thread id answer for one, as measured on Windows
/// (scripts/windows-oracle/threadend.c, "calls that name a thread"; the
/// same for a thread that ended and an id that never was):
/// EnumThreadWindows TRUE, no window, ERROR_INVALID_PARAMETER;
/// GetGUIThreadInfo, AttachThreadInput and SetWindowsHookEx FALSE with
/// ERROR_INVALID_PARAMETER; PostThreadMessage FALSE with
/// ERROR_INVALID_THREAD_ID; GetKeyboardLayout and GetThreadDesktop 0, the
/// last error left as it was.
///
/// And the same for a thread that runs but has made no USER call (#879:
/// the file's "a running thread that made no USER call" lines): it has
/// no message queue, so there is nothing to post to, attach, hook or ask
/// about. A thread makes its first such call in [`made_call`].
pub fn no_such_thread(ctx: &ApiContext, thread: u32, current: u32) -> bool {
    if thread == 0 || thread == current {
        return false;
    }
    if crate::win32::tid::made_no_user_call(thread) {
        // (But not a thread that has a window, however it came by it.)
        return !ctx.shared.borrow().gui.windows.iter().any(|window| window.thread == thread);
    }
    !crate::win32::tid::alive(thread) && !crate::win32::sync::thread_exists(ctx, thread)
}

/// `thread` calls `name` of `dll`: with its first call into USER or GDI
/// it becomes a GUI thread (`tid::became_gui`), as on Windows, where a
/// thread gets its message queue with its first call into win32k
/// (PeekMessage, GetMessage, CreateWindow, IsGUIThread(TRUE), ...).
/// Calls that never get there do not make it one: the DLLs without
/// windows ([`PLAIN_DLLS`]) and USER32's plain user-mode code (text and
/// rectangle helpers). Any other DLL's call counts, for what it does
/// with windows underneath (COM's apartments, common controls, dialogs):
/// better a thread taken for a GUI thread a call early than a message
/// refused to one that has a queue.
pub fn made_call(ctx: &ApiContext, thread: u32, dll: &str, name: &ImportName) {
    // (The last thread marked: most calls are the same thread's again.)
    if ctx.shared.borrow().gui.gui_thread_seen == thread || !makes_gui_thread(dll, name) {
        return;
    }
    crate::win32::tid::became_gui(thread);
    ctx.shared.borrow_mut().gui.gui_thread_seen = thread;
}

/// DLLs whose calls never reach USER or GDI (lower case, without `.dll`;
/// a name that starts with one of the prefixes).
const PLAIN_DLLS: [&str; 15] = [
    "kernel32", "kernelbase", "ntdll", "advapi32", "msvcrt", "msvcr", "msvcp", "vcruntime", "ucrtbase", "api-ms-win-crt", "api-ms-win-core", "ws2_32", "wsock32", "bcrypt", "version",
];

/// Whether a call of `name` in `dll` gives its thread a message queue
/// ([`made_call`]).
pub fn makes_gui_thread(dll: &str, name: &ImportName) -> bool {
    let dll = crate::win32::AsciiLower::new(dll);
    let dll = dll.as_str();
    if PLAIN_DLLS.iter().any(|plain| dll.starts_with(plain)) {
        return false;
    }
    if dll != "user32.dll" && dll != "user32" {
        return true;
    }
    // USER32's code that stays in user mode.
    !name.as_str().is_some_and(|name| {
        ["wsprintf", "wvsprintf", "Char", "IsChar", "LoadString", "OemTo"].iter().any(|prefix| name.starts_with(prefix))
            || matches!(name, "SetRect" | "SetRectEmpty" | "CopyRect" | "InflateRect" | "OffsetRect" | "IntersectRect" | "UnionRect" | "SubtractRect" | "IsRectEmpty" | "EqualRect" | "PtInRect")
    })
}

/// Whether the calling thread's WH_CBT hooks refuse `code` (one returned
/// nonzero), as Windows asks them before HCBT_ACTIVATE, HCBT_SETFOCUS,
/// HCBT_MINMAX, HCBT_SYSCOMMAND and HCBT_DESTROYWND (#793).
pub fn cbt_refuses(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, wparam: u32, lparam: u32) -> bool {
    hooked(ctx, memory, WH_CBT) && call_hooks(ctx, memory, WH_CBT, code, wparam, lparam).is_some_and(|r| r != 0)
}

/// CallNextHookEx(hook, code, wParam, lParam): the hooks after the one
/// the calling thread is in, as Windows goes on (it ignores `hook`; OTW
/// takes it only outside any hook). The structure the chain started with
/// goes on when the hook hands on the copy it was given in its own form,
/// what it changed in a CBT_CREATEWNDW copied over first (#793). A
/// message's text (WH_CALLWNDPROC, WH_CALLWNDPROCRET) is converted along
/// the chain, as Windows converts it: after an ANSI hook, the next hooks
/// get what the code page kept of a W sender's text (a Unicode hook
/// after it Żółw as "Zólw" in UTF-16), while a Unicode hook first gets
/// it whole and the window always does. Measured on Windows Server 2025
/// (10.0.26100.34034, WCTOMB.EXE's cwp-a-first-* and cwp-w-first-* lines,
/// windows-oracle run 50307884638; cwp-w-settext the same on Server
/// 2022, run 50303745427), #825.
fn call_next_hook(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> Option<u32> {
    let (code, wparam, lparam) = (args[1], args[2], args[3]);
    let thread = memory.current_thread();
    let current = ctx.shared.borrow().gui.running_hooks.iter().rev().find(|r| r.thread == thread).copied();
    let Some(current) = current else {
        let kind = ctx.shared.borrow().gui.hooks.iter().find(|h| h.handle == args[0]).map(|h| h.kind)?;
        return call_hooks_from(ctx, memory, kind, args[0], code, wparam, lparam);
    };
    // A low-level chain is one across threads and processes (#815): past
    // the thread's last hook, the next thread's are asked, and their
    // answer is this call's.
    if matches!(current.kind, crate::win32::llhook::WH_KEYBOARD_LL | crate::win32::llhook::WH_MOUSE_LL) {
        return call_hooks_from(ctx, memory, current.kind, current.handle, code, wparam, lparam)
            .or_else(|| crate::win32::llhook::hand_on(ctx, memory, current.kind, wparam, lparam));
    }
    if lparam == 0 || lparam != current.handed || current.handed == current.original {
        return call_hooks_from(ctx, memory, current.kind, current.handle, code, wparam, lparam);
    }
    let text = match current.kind {
        WH_CALLWNDPROC => Some((crate::win32::x64::CWPSTRUCT, 0)),
        WH_CALLWNDPROCRET => Some((crate::win32::x64::CWPRETSTRUCT, 1)),
        _ => None,
    };
    if let Some((layout, index)) = text {
        let handed = crate::win32::x64::View::new(memory, &layout, current.handed).get32(memory, index);
        let original = crate::win32::x64::View::new(memory, &layout, current.original).get32(memory, index);
        let ansi = {
            let shared = ctx.shared.borrow();
            shared.gui.hooks.iter().find(|h| h.handle == current.handle).is_some_and(|h| h.proc_va != 0 && !shared.gui.unicode_procs.contains(&h.proc_va))
        };
        if ansi && handed != original {
            // An ANSI hook hands on the text it was given, in the code
            // page: that is all the hooks after it get.
            return crate::win32::unicode::with_text_alone(ctx, || call_hooks_from(ctx, memory, current.kind, current.handle, code, wparam, current.handed));
        }
        return call_hooks_from(ctx, memory, current.kind, current.handle, code, wparam, current.original);
    }
    let create = current.kind == WH_CBT && code == HCBT_CREATEWND;
    if create {
        crate::win32::unicode::create_fields_back(memory, current.handed, current.original);
    }
    let result = call_hooks_from(ctx, memory, current.kind, current.handle, code, wparam, current.original);
    if create {
        crate::win32::unicode::create_fields_back(memory, current.original, current.handed);
    }
    result
}

const WH_CBT: i32 = 5;
const WH_CALLWNDPROC: i32 = 4;
const WH_CALLWNDPROCRET: i32 = 12;
const HC_ACTION: u32 = 0;
const HCBT_MINMAX: u32 = 1;
const HCBT_CREATEWND: u32 = 3;
const HCBT_DESTROYWND: u32 = 4;
const HCBT_ACTIVATE: u32 = 5;
const HCBT_SYSCOMMAND: u32 = 8;
const HCBT_SETFOCUS: u32 = 9;

// ── Invalidation ─────────────────────────────────────────────────────────

/// A rectangle a program gives in `hwnd`'s client coordinates
/// (InvalidateRect's, ValidateRect's) in the device units the update
/// region is kept in: mirrored for a mirrored window (#811).
fn device_rect(gui: &GuiState, hwnd: u32, rect: Option<Rect>) -> Option<Rect> {
    match (rect, gui.window(hwnd)) {
        (Some(rect), Some(window)) => Some(rtl::client_rect_flip(window, rect.normalized())),
        (rect, _) => rect,
    }
}

/// Add `rect` (client coordinates, `None` = whole client) to the update
/// region. Children overlapping the area are invalidated too unless the
/// window clips its children.
pub fn invalidate(
    gui: &mut GuiState,
    hwnd: u32,
    rect: Option<Rect>,
    erase: bool,
    all_children: bool,
) {
    let Some(window) = gui.window(hwnd) else {
        return;
    };
    let (cw, ch) = client_size(window);
    let client = Rect::new(0, 0, cw, ch);
    let area = rect
        .map(|r| r.normalized().intersect(&client))
        .unwrap_or(client);
    let clip_children = window.style & WS_CLIPCHILDREN != 0;
    if let Some(window) = gui.window_mut(hwnd) {
        if !area.is_empty() {
            window.update = window.update.union_rect(&area);
            window.erase |= erase;
        }
        if rect.is_none() {
            window.nc_dirty = true;
        }
    }
    gui.mark_dirty();
    if area.is_empty() {
        return;
    }
    if all_children || !clip_children {
        let Some(parent) = gui.window(hwnd).cloned() else {
            return;
        };
        for child in children(gui, hwnd) {
            let Some(child_window) = gui.window(child) else {
                continue;
            };
            if !child_window.visible {
                continue;
            }
            // (Where it is in a mirrored parent, #811; the update regions
            // are in device units.)
            let child_x = rtl::child_left(&parent, child_window);
            let child_rect = Rect::sized(
                child_x,
                child_window.y,
                child_window.width,
                child_window.height,
            );
            let overlap = area.intersect(&child_rect);
            if overlap.is_empty() {
                continue;
            }
            let (l, t, _, _) = nc_insets(child_window);
            let local = overlap.offset(-child_x - l, -child_window.y - t);
            if let Some(child_window) = gui.window_mut(child) {
                child_window.nc_dirty = true;
            }
            // A parent that paints over its children invalidates the
            // whole overlapping subtree, whatever the children clip.
            invalidate(gui, child, Some(local), erase, true);
        }
    }
}

/// Invalidate a window completely, including its frame and descendants.
pub fn invalidate_all(gui: &mut GuiState, hwnd: u32) {
    if let Some(window) = gui.window_mut(hwnd) {
        window.nc_dirty = true;
    }
    invalidate(gui, hwnd, None, true, true);
}

/// Invalidate the part of `parent`'s client area covered by `rect`
/// (parent client coordinates), e.g. after a child moved away.
fn invalidate_parent_area(gui: &mut GuiState, parent: u32, rect: Rect) {
    if parent == 0 {
        return;
    }
    invalidate(gui, parent, Some(rect), true, false);
}

fn validate(gui: &mut GuiState, hwnd: u32, rect: Option<Rect>) {
    if let Some(window) = gui.window_mut(hwnd) {
        match rect {
            Some(rect) => window.update = window.update.subtract_rect(&rect.normalized()),
            None => {
                window.update = Region::empty();
                window.erase = false;
            }
        }
    }
}

/// Windows in painting order: top-level windows bottom to top, each followed
/// by its descendants (parents before children).
/// The order windows get WM_PAINT in, as Windows picks them: a window
/// before its children, and siblings from the top of the z-order down (so
/// where siblings that do not clip each other overlap, the lower one paints
/// last and shows: a dialog a program puts over controls of its parent).
fn paint_order(gui: &GuiState) -> Vec<u32> {
    fn walk(gui: &GuiState, hwnd: u32, out: &mut Vec<u32>) {
        out.push(hwnd);
        for child in children(gui, hwnd).into_iter().rev() {
            walk(gui, child, out);
        }
    }
    let mut out = Vec::new();
    for window in &gui.windows {
        if window.parent == 0 || window.style & WS_CHILD == 0 {
            walk(gui, window.hwnd, &mut out);
        }
    }
    out
}

/// Paint pending non-client areas and pick the next window that needs
/// WM_PAINT (optionally restricted to `filter` and its descendants).
fn next_paint(shared: &mut SharedState, filter: u32, thread: u32) -> Option<u32> {
    let order = paint_order(&shared.gui);
    for hwnd in order {
        if !is_visible_chain(&shared.gui, hwnd) || !owned_by(&shared.gui, hwnd, thread) {
            continue;
        }
        if filter != 0 && hwnd != filter && !is_descendant(&shared.gui, hwnd, filter) {
            continue;
        }
        let (nc_dirty, needs_paint) = match shared.gui.window(hwnd) {
            Some(w) => (w.nc_dirty, !w.update.is_empty()),
            None => continue,
        };
        if nc_dirty {
            if let Some(w) = shared.gui.window_mut(hwnd) {
                w.nc_dirty = false;
            }
            paint_nc(shared, hwnd);
        }
        if needs_paint {
            return Some(hwnd);
        }
    }
    None
}

pub fn is_descendant(gui: &GuiState, hwnd: u32, ancestor: u32) -> bool {
    let mut current = hwnd;
    for _ in 0..32 {
        let Some(window) = gui.window(current) else {
            return false;
        };
        if window.parent == 0 || window.style & WS_CHILD == 0 {
            return false;
        }
        if window.parent == ancestor {
            return true;
        }
        current = window.parent;
    }
    false
}

// ── Window lifecycle ─────────────────────────────────────────────────────

/// Register the built-in control classes once per process.
/// LOGFONTA of the system's fonts as Windows has had them since Vista:
/// Segoe UI 9 (an em of 12 pixels at 96 dpi), regular — the caption,
/// small caption, menu, status, message and icon title fonts alike
/// (Selawik stands in for Segoe UI). Dialogs take their template's font
/// (`controls::create_dialog_from`), as Windows' DS_SETFONT ones do.
fn system_logfont() -> Vec<u8> {
    let (face, height) = MESSAGE_FONT;
    let mut font = vec![0u8; 60];
    font[0..4].copy_from_slice(&height.to_le_bytes());
    font[16..20].copy_from_slice(&400u32.to_le_bytes());
    font[28..28 + face.len()].copy_from_slice(face.as_bytes());
    font
}

/// The system's message font (and its caption, menu, status and icon
/// title fonts): face and LOGFONT height, Segoe UI 9 at 96 dpi.
pub const MESSAGE_FONT: (&str, i32) = ("Segoe UI", -12);

/// The common controls COMCTL32 provides; a genuine COMCTL32 registers
/// its own.
pub const COMMON_CONTROL_CLASSES: [&str; 14] = [
    "msctls_progress32",
    "ComboBoxEx32",
    "ToolbarWindow32",
    "msctls_statusbar32",
    "SysListView32",
    "SysTabControl32",
    "SysTreeView32",
    "tooltips_class32",
    "ReBarWindow32",
    "SysHeader32",
    "SysDateTimePick32",
    "SysMonthCal32",
    "msctls_updown32",
    "msctls_trackbar32",
];

fn has_genuine_comctl32(ctx: &ApiContext) -> bool {
    ctx.modules
        .borrow()
        .iter()
        .any(|m| m.name.eq_ignore_ascii_case("comctl32.dll"))
}

/// A genuine COMCTL32 is being loaded: drop the subsystem's versions of its
/// classes so that it registers its own.
pub fn yield_common_controls(ctx: &ApiContext) {
    ctx.shared
        .borrow_mut()
        .gui
        .classes
        .retain(|c| !COMMON_CONTROL_CLASSES.iter().any(|n| c.name.eq_ignore_ascii_case(n)));
}

pub fn ensure_builtin_classes(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    if shared
        .gui
        .classes
        .iter()
        .any(|c| c.name.eq_ignore_ascii_case("Button"))
    {
        return;
    }
    let builtin = |name: &str| ctx.builtin_proc(name);
    let classes: [(&str, &str, u32, u32); 30] = [
        ("msctls_progress32", "OTW_ProgressProc", 0x08, 16),
        ("ComboBoxEx32", "OTW_ComboBoxExProc", 0x08, 6),
        ("SysTreeView32", "OTW_TreeViewProc", 0x08, 0),
        ("ReBarWindow32", "OTW_RebarProc", 0x08, 0),
        ("tooltips_class32", "OTW_TooltipProc", 0x08, 0),
        ("RICHEDIT", "OTW_RichEditProc", 0x08, 6),
        // RICHED20.DLL's and MSFTEDIT.DLL's classes.
        ("RichEdit20W", "OTW_RichEditProc", 0x08, 6),
        ("RichEdit20A", "OTW_RichEditProc", 0x08, 6),
        ("RICHEDIT50W", "OTW_RichEditProc", 0x08, 6),
        // COMCTL32 6's link control (#960).
        ("SysLink", "OTW_SysLinkProc", 0x08, 16),
        ("OTW_ColorPanel", "OTW_ColorPanelProc", 0x08, 0),
        ("ToolbarWindow32", "OTW_ToolbarProc", 0x08, 0),
        ("msctls_statusbar32", "OTW_StatusProc", 0x08, 0),
        ("SysListView32", "OTW_ListViewProc", 0x08, 0),
        ("SysHeader32", "OTW_HeaderProc", 0x08, 0),
        // The date and time picker and its month calendar (#626).
        ("SysDateTimePick32", "OTW_DateTimeProc", 0x08, 0),
        ("SysMonthCal32", "OTW_MonthCalProc", 0x08, 0),
        // The up-down control (#635): CS_VREDRAW | CS_HREDRAW.
        ("msctls_updown32", "OTW_UpDownProc", 0x3, 0),
        ("SysTabControl32", "OTW_TabProc", 0x08, 0),
        ("Button", "OTW_ButtonProc", 0x0B, 16),
        ("Edit", "OTW_EditProc", 0x08, 6),
        ("Static", "OTW_StaticProc", 0x08, 16),
        ("ListBox", "OTW_ListBoxProc", 0x08, 6),
        ("ComboBox", "OTW_ComboBoxProc", 0x08, 6),
        ("ComboLBox", "OTW_ListBoxProc", 0x08, 6),
        ("ScrollBar", "OTW_ScrollBarProc", 0x0B, 6),
        ("MDIClient", "OTW_MDIClientProc", 0, 0),
        ("#32770", "DefDlgProcA", 0x08, 30),
        ("#32768", "OTW_MenuProc", 0x08, 0),
        // The trackbar (#916), last: the classes before it keep their
        // atoms.
        ("msctls_trackbar32", "OTW_TrackbarProc", 0x08, 0),
    ];
    let genuine_comctl32 = has_genuine_comctl32(ctx);
    for (name, proc_name, style, extra) in classes {
        if genuine_comctl32 && COMMON_CONTROL_CLASSES.contains(&name) {
            continue;
        }
        let atom = 0xC000 + shared.gui.classes.len() as u32;
        shared.gui.classes.push(GuestClass {
            name: name.to_owned(),
            wndproc: builtin(proc_name),
            style,
            wnd_extra: extra,
            background: if name == "#32770" {
                SYSBRUSH_BASE + 15 * 4
            } else {
                0
            },
            // As Windows' own classes: the I-beam over text, else the arrow.
            cursor: builtin_class_cursor(name).handle(),
            atom,
            ..GuestClass::default()
        });
    }
}

const SPI_SETDESKWALLPAPER: u32 = 0x14;
const SPI_GETDESKWALLPAPER: u32 = 0x73;

/// The program's user's `HKEY_CURRENT_USER` key path.
fn user_hive(ctx: &ApiContext) -> String {
    ctx.shared.borrow().token.hkcu().join("\\")
}

/// The background on the screen (as the shell showed it), else the
/// user's as kept.
fn desk_wallpaper(ctx: &ApiContext) -> crate::win32::wallpaper::Wallpaper {
    crate::win32::wallpaper::current().unwrap_or_else(|| crate::win32::wallpaper::Wallpaper::load(&user_hive(ctx)))
}

/// SPI_SETDESKWALLPAPER: the picture at `path_va` ("" for none; NULL for
/// the default one; SETWALLPAPER_DEFAULT, -1, the user's kept one) is the
/// background; SPIF_UPDATEINIFILE (1) keeps it as the user's. FALSE (and
/// ERROR_FILE_NOT_FOUND) for a picture that is not there or not one OTW
/// reads.
fn set_desk_wallpaper(ctx: &ApiContext, memory: &mut dyn GuestMemory, path_va: u32, flags: u32) -> u32 {
    use crate::win32::wallpaper::{self, Wallpaper};
    let hive = user_hive(ctx);
    let wallpaper = match path_va {
        0 => Wallpaper::default(),
        u32::MAX => Wallpaper::load(&hive),
        _ => {
            let path = String::from_utf8_lossy(&crate::win32::crt::read_path(ctx, memory, path_va)).into_owned();
            let path = path.trim().to_string();
            if !path.is_empty() {
                let readable = crate::win32::crt::host_path_in(ctx, path.as_bytes())
                    .and_then(|host| std::fs::read(host).ok())
                    .is_some_and(|bytes| crate::win32::jpeg::is_jpeg(&bytes) || crate::win32::png::is_png(&bytes) || bytes.starts_with(b"BM"));
                if !readable {
                    ctx.shared.borrow_mut().last_error = 2;
                    return 0;
                }
            }
            Wallpaper { image: path, ..desk_wallpaper(ctx) }
        }
    };
    let keep = flags & 1 != 0;
    if keep {
        wallpaper.save(&hive);
    }
    wallpaper::request(wallpaper, keep);
    1
}

/// The cursor of a built-in control class.
fn builtin_class_cursor(name: &str) -> crate::win32::cursor::Shape {
    use crate::win32::cursor::Shape;
    if name.eq_ignore_ascii_case("Edit") || name.to_ascii_uppercase().starts_with("RICHEDIT") {
        Shape::IBeam
    } else {
        Shape::Arrow
    }
}

/// DefWindowProc's WM_SETCURSOR for a window that is not a child whose
/// parent set the cursor: the class's cursor over the client area, the
/// resize cursors over the sizing borders, the arrow elsewhere. Returns
/// whether it set one (TRUE stops further processing).
pub fn default_set_cursor(gui: &mut GuiState, hwnd: u32, hit: i32) -> bool {
    use crate::win32::cursor::Shape;
    if hit == HTCLIENT {
        let class = gui.window(hwnd).map(|w| w.class.clone()).unwrap_or_default();
        let cursor = find_class(gui, &class).map(|c| c.cursor).unwrap_or(0);
        if cursor == 0 {
            return false;
        }
        gui.shown.set_cursor_handle(cursor);
        return true;
    }
    gui.shown.set_cursor_handle(Shape::for_hit_test(hit).unwrap_or(Shape::Arrow).handle());
    true
}

fn find_class<'a>(gui: &'a GuiState, class_va_or_name: &str) -> Option<&'a GuestClass> {
    gui.classes
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(class_va_or_name))
}

fn class_name_from(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32) -> String {
    if va < 0x10000 {
        return class_name_of_atom(ctx, va);
    }
    String::from_utf8_lossy(&read_cstr(memory, va)).into_owned()
}

/// The name of the class with atom `va` (the built-in ones included).
pub fn class_name_of_atom(ctx: &ApiContext, va: u32) -> String {
    {
        let shared = ctx.shared.borrow();
        if let Some(class) = shared.gui.classes.iter().find(|c| c.atom == va) {
            return class.name.clone();
        }
        return match va {
            0x80 => "Button".into(),
            0x81 => "Edit".into(),
            0x82 => "Static".into(),
            0x83 => "ListBox".into(),
            0x84 => "ScrollBar".into(),
            0x85 => "ComboBox".into(),
            0x8002 => "#32770".into(),
            _ => format!("#{va}"),
        };
    }
}

/// `FindWindowEx`: the first window, from the top of the z-order, among
/// the children of `parent` (top-level windows when 0) after `after`, with
/// the class and title asked for (any when None).
pub fn find_window(gui: &GuiState, parent: u32, after: u32, class: Option<&str>, title: Option<&str>) -> u32 {
    let mut siblings = gui
        .windows
        .iter()
        .rev()
        .filter(|w| if parent == 0 { w.style & WS_CHILD == 0 } else { w.parent == parent });
    if after != 0 {
        // Skip up to and including `after`.
        if !siblings.by_ref().any(|w| w.hwnd == after) {
            return 0;
        }
    }
    siblings
        .find(|w| {
            class.is_none_or(|c| w.class.eq_ignore_ascii_case(c)) && title.is_none_or(|t| w.title == t)
        })
        .map(|w| w.hwnd)
        .unwrap_or(0)
}

/// HWND_MESSAGE, the parent of message-only windows.
pub const HWND_MESSAGE: u32 = 0xFFFF_FFFD;

/// `FindWindow` / `FindWindowEx`: the process's own windows first, then,
/// for top-level windows (`parent` 0, or HWND_MESSAGE for message-only
/// ones), every other process's, as Windows looks through the whole
/// desktop: a program's second instance finds the first one's window
/// (Firefox's remote window, #120).
pub fn find_any_window(ctx: &ApiContext, parent: u32, after: u32, class: Option<&str>, title: Option<&str>) -> u32 {
    let (own, me) = {
        let shared = ctx.shared.borrow();
        (find_window(&shared.gui, parent, after, class, title), shared.pid)
    };
    if own != 0 || (parent != 0 && parent != HWND_MESSAGE) {
        return own;
    }
    // After one of its own windows: the others' come below them.
    let after = if after != 0 && ctx.shared.borrow().gui.window(after).is_some() { 0 } else { after };
    crate::win32::kobj::with(|k| k.find_top_level(me, after, parent == HWND_MESSAGE, class, title))
}

/// Parameters of `CreateWindowExA`.
#[derive(Clone, Debug, Default)]
pub struct CreateParams {
    pub ex_style: u32,
    pub class: String,
    pub class_va: u32,
    pub title: Vec<u8>,
    pub title_va: u32,
    pub style: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub parent: u32,
    pub menu: u32,
    pub instance: u32,
    pub param: u32,
    /// Made by a W function (CreateWindowExW, a Unicode dialog's
    /// template): IsWindowUnicode of a built-in control (#675).
    pub wide: bool,
    /// The title as UTF-16 (a dialog template's), when it says more than
    /// `title` (#677).
    pub title_wide: Option<Vec<u16>>,
}

/// A window's style as GetWindowLong(GWL_STYLE) gives it: the bits OTW
/// keeps apart (WS_VISIBLE, WS_DISABLED, WS_MAXIMIZE, WS_MINIMIZE) in.
pub fn full_style(window: &GuestWindow) -> u32 {
    window.style
        | if window.visible { WS_VISIBLE } else { 0 }
        | if window.disabled { WS_DISABLED } else { 0 }
        | if window.maximized { WS_MAXIMIZE } else { 0 }
        | if window.minimized { WS_MINIMIZE } else { 0 }
}

/// A drop-down combo box's list (ComboLBox), which Windows makes a
/// WS_CHILD of the desktop and OTW keeps as a popup owned by the combo's
/// window (so that it shows above it). What a program asks of it is
/// Windows' (#995: Windows Server 2022 and 2025, user940.c `994` and
/// `995`, run 50504955567): GetParent and GA_PARENT the desktop, GA_ROOT
/// the list, GA_ROOTOWNER the desktop, no owner (GW_OWNER,
/// GWLP_HWNDPARENT), style 44808041 (WS_CHILD | WS_CLIPSIBLINGS |
/// WS_BORDER | the list's), ex style WS_EX_TOOLWINDOW, and while it is
/// dropped WS_VISIBLE and WS_EX_TOPMOST.
pub fn desktop_child(window: &GuestWindow) -> bool {
    window.style & WS_POPUP != 0 && window.style & WS_CHILD == 0 && window.control.combo_of != 0 && window.class.eq_ignore_ascii_case("ComboLBox")
}

/// GetWindowLong(GWL_STYLE): [`full_style`], a drop-down combo's list's
/// WS_CHILD where OTW keeps WS_POPUP ([`desktop_child`]).
pub fn reported_style(window: &GuestWindow) -> u32 {
    if desktop_child(window) {
        (full_style(window) & !WS_POPUP) | WS_CHILD
    } else {
        full_style(window)
    }
}

/// GetWindowLong(GWL_EXSTYLE): a dropped combo's list is topmost
/// ([`desktop_child`]).
pub fn reported_ex_style(window: &GuestWindow) -> u32 {
    if desktop_child(window) && window.visible {
        window.ex_style | WS_EX_TOPMOST
    } else {
        window.ex_style
    }
}

/// WS_EX_WINDOWEDGE as CreateWindowEx and SetWindowLong(GWL_EXSTYLE)
/// put it (#953, scripts/windows-oracle/user940.c, run 50496517569):
/// there exactly when the style has WS_DLGFRAME or WS_THICKFRAME or the
/// ex style WS_EX_DLGMODALFRAME, whatever was asked; CreateWindowEx's
/// CREATESTRUCT says it already in HCBT_CREATEWND.
pub fn with_window_edge(style: u32, ex_style: u32) -> u32 {
    if style & (WS_DLGFRAME | WS_THICKFRAME) != 0 || ex_style & WS_EX_DLGMODALFRAME != 0 {
        ex_style | WS_EX_WINDOWEDGE
    } else {
        ex_style & !WS_EX_WINDOWEDGE
    }
}

/// The styles CreateWindowEx gives a window before WM_NCCREATE (#953,
/// run 50496517569): one neither WS_POPUP nor WS_CHILD gets WS_CAPTION
/// and WS_CLIPSIBLINGS, and with its caption WS_EX_WINDOWEDGE (style 0
/// is 04c00000, ex style 100); a WS_POPUP one (WS_CHILD | WS_POPUP too)
/// WS_CLIPSIBLINGS; a child nothing.
pub fn made_styles(style: u32, ex_style: u32) -> (u32, u32) {
    if style & WS_POPUP != 0 {
        (style | WS_CLIPSIBLINGS, ex_style)
    } else if style & WS_CHILD == 0 {
        (style | WS_CAPTION | WS_CLIPSIBLINGS, ex_style | WS_EX_WINDOWEDGE)
    } else {
        (style, ex_style)
    }
}

/// WM_CANCELMODE.
pub const WM_CANCELMODE: u32 = 0x001F;

/// WM_STYLECHANGING and WM_STYLECHANGED.
pub const WM_STYLECHANGING: u32 = 0x007C;
pub const WM_STYLECHANGED: u32 = 0x007D;

/// SetWindowLong(GWL_STYLE or GWL_EXSTYLE) as Windows does it (#634):
/// the window is sent WM_STYLECHANGING(index, STYLESTRUCT{old, new}) and
/// takes the styleNew it leaves (WS_MINIMIZE kept while minimized,
/// WS_EX_TOPMOST left as it is: SetWindowPos's alone),
/// then WM_STYLECHANGED with the old and the new. The old style, or None
/// for no such window.
pub fn set_style(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: i32, value: u32) -> Option<u32> {
    let (old, desktop_child) = {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(hwnd)?;
        let old = if index == -16 { reported_style(window) } else { reported_ex_style(window) };
        (old, desktop_child(window))
    };
    // STYLESTRUCT: two DWORDs in both layouts.
    let block = scratch(ctx, 8);
    let mut new = value;
    if block != 0 {
        let _ = memory.write_u32(block, old);
        let _ = memory.write_u32(block + 4, value);
        send(ctx, memory, hwnd, WM_STYLECHANGING, index as u32, block);
        new = memory.read_u32(block + 4).unwrap_or(value);
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let Some(window) = shared.gui.window_mut(hwnd) else {
            free_scratch(ctx, block);
            return None;
        };
        if index == -16 {
            if window.minimized {
                new |= WS_MINIMIZE;
            }
            // (A top-level window keeps WS_CLIPSIBLINGS, a WS_POPUP
            // one too with WS_CHILD, #953.)
            if new & WS_CHILD == 0 || new & WS_POPUP != 0 {
                new |= WS_CLIPSIBLINGS;
            }
            // (A combo's list kept a popup, as it said WS_CHILD, #995.)
            let kept = if desktop_child && new & (WS_CHILD | WS_POPUP) == WS_CHILD { (new & !WS_CHILD) | WS_POPUP } else { new };
            window.style = kept & !(WS_VISIBLE | WS_DISABLED | WS_MAXIMIZE | WS_MINIMIZE);
            window.visible = new & WS_VISIBLE != 0;
            window.disabled = new & WS_DISABLED != 0;
        } else {
            new = (new & !WS_EX_TOPMOST) | (window.ex_style & WS_EX_TOPMOST);
            // (WS_EX_WINDOWEDGE as the style says, #953.)
            new = with_window_edge(window.style, new);
            window.ex_style = new;
        }
        window.nc_dirty = true;
    }
    if block != 0 {
        let _ = memory.write_u32(block, old);
        let _ = memory.write_u32(block + 4, new);
        send(ctx, memory, hwnd, WM_STYLECHANGED, index as u32, block);
        free_scratch(ctx, block);
    }
    Some(old)
}

/// RegisterWindowMessage (and RegisterClipboardFormat): one atom per
/// name without case; the first registration's spelling is the one
/// GetClipboardFormatName gives back (#520).
pub fn register_message(ctx: &ApiContext, name: &str) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let index = match shared.gui.atoms.iter().position(|a| a.eq_ignore_ascii_case(name)) {
        Some(index) => index,
        None => {
            shared.gui.atoms.push(name.to_string());
            shared.gui.atoms.len() - 1
        }
    };
    0xC000 + index as u32
}

/// Allocate a scratch block of guest memory for message structures.
pub fn scratch(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

pub fn free_scratch(ctx: &ApiContext, va: u32) {
    if va != 0 {
        ctx.shared.borrow_mut().heap.free(va);
    }
}

pub fn create_window(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    params: CreateParams,
) -> u32 {
    ensure_builtin_classes(ctx);
    let CreateParams {
        ex_style,
        class,
        style,
        parent,
        ..
    } = params.clone();
    // (After SetProcessDefaultLayout(LAYOUT_RTL) a window made with no
    // parent or owner is mirrored, #811.)
    let ex_style = rtl::with_process_layout(ex_style, parent, &class, ctx.shared.borrow().ext.find::<rtl::ProcessLayout>().copied().unwrap_or_default());
    let ex_style = with_window_edge(style, ex_style);
    let (class_record, screen) = {
        let shared = ctx.shared.borrow();
        (find_class(&shared.gui, &class).cloned(), shared.gui.screen)
    };
    let Some(class_record) = class_record else {
        eprintln!("[user] CreateWindowExA: unknown class {class:?}");
        ctx.shared.borrow_mut().last_error = 1407; // ERROR_CANNOT_FIND_WND_CLASS
        return 0;
    };
    let child = style & WS_CHILD != 0;
    if child && parent == 0 {
        return 0;
    }
    let (mut x, mut y, mut width, mut height) = (params.x, params.y, params.width, params.height);
    let combo = combo_class(ctx, &class_record.name, class_record.wndproc);
    // (What a drop-down combo box is made with past its field is its
    // list's room, #861.)
    let mut drop_height = 0;
    if let Some(closed) = closed_combo_height(ctx, 0, combo, style) {
        drop_height = height.saturating_sub(closed).max(0);
        height = closed;
    }
    // (A scroll bar control's alignment styles and a size box: #859.)
    if class_record.name.eq_ignore_ascii_case("ScrollBar") && width != CW_USEDEFAULT {
        (x, y, width, height) = scrollinfo::control_rect(style, (x, y, width, height));
    }
    if !child {
        let cascade = {
            let shared = ctx.shared.borrow();
            shared
                .gui
                .windows
                .iter()
                .filter(|w| w.parent == 0 && w.style & WS_CAPTION != 0)
                .count() as i32
                % 8
        };
        if x == CW_USEDEFAULT {
            x = 24 + cascade * 26;
            y = 16 + cascade * 26;
        }
        if width == CW_USEDEFAULT {
            width = (screen.0 * 3 / 4).min(800);
            height = ((screen.1 - TASKBAR_HEIGHT) * 3 / 4).min(600);
        }
        if y == CW_USEDEFAULT {
            y = 16 + cascade * 26;
        }
    } else {
        if x == CW_USEDEFAULT {
            x = 0;
            y = 0;
        }
        if width == CW_USEDEFAULT {
            width = 0;
            height = 0;
        }
    }
    let menu_handle = if !child && params.menu == 0 && class_record.menu_name != 0 {
        crate::win32::menu::load_menu(ctx, memory, class_record.instance, class_record.menu_name)
    } else if !child {
        params.menu
    } else {
        0
    };
    let (owner, parent_hwnd) = if child {
        (0, parent)
    } else {
        let owner = if parent != 0 {
            ctx.shared
                .borrow()
                .gui
                .top_level_for(parent)
                .unwrap_or(parent)
        } else {
            0
        };
        (owner, 0)
    };

    // (An ANSI edit's text is in the input code page, #696.)
    let input_code_page = crate::win32::unicode::input_code_page(ctx);
    let hwnd = {
        let mut shared = ctx.shared.borrow_mut();
        let hwnd = shared.new_hwnd();
        let wndproc = class_record.wndproc;
        let is_edit = class.eq_ignore_ascii_case("edit");
        if is_edit {
            shared.gui.edit_hwnd = hwnd;
        }
        let ex_style = crate::win32::gdi::mirror::inherited_ex_style(ex_style, style, shared.gui.window(parent_hwnd).map(|p| p.ex_style));
        let (style, ex_style) = if is_edit { rtl::edit_styles(style, ex_style) } else { (style, ex_style) };
        // An edit made with WS_BORDER and no client edge has no border
        // of the window's: it drops the style, its client area is the
        // whole window, and it draws the line itself (#862: Windows'
        // says style 50000080 and a client area 150 x 24 for one made
        // 150 x 24 with WS_BORDER; with WS_EX_CLIENTEDGE too it keeps
        // the style, 50800080, and has 144 x 18. Run 50366315121.)
        let edit_border = is_edit && style & WS_CAPTION == WS_BORDER && ex_style & WS_EX_CLIENTEDGE == 0;
        let style = if edit_border { style & !WS_BORDER } else { style };
        // The title as UTF-16: a template's, or CreateWindowExW's whole
        // (#668, #677).
        let title_units = params.title_wide.clone().or_else(|| match &shared.gui.wide_arg {
            Some((ansi, units)) if *ansi == params.title => Some(units.clone()),
            _ => None,
        });
        // (A window's thread is a GUI thread, whoever made the window
        // for it: #879.)
        crate::win32::tid::became_gui(memory.current_thread());
        let window = GuestWindow {
            hwnd,
            thread: memory.current_thread(),
            class: class_record.name.clone(),
            combo,
            title: match &title_units {
                Some(units) => String::from_utf16_lossy(units),
                None => crate::win32::unicode::ansi_to_string(&params.title),
            },
            parent: parent_hwnd,
            x,
            y,
            width: width.clamp(0, WINDOW_SIZE_LARGEST),
            height: height.clamp(0, WINDOW_SIZE_LARGEST),
            style: style & !(WS_VISIBLE | WS_MAXIMIZE | WS_MINIMIZE),
            // (A child of a mirrored window is mirrored, #805; an edit
            // turns its right-to-left styles round instead, #821.)
            ex_style,
            wndproc,
            owner,
            id: if child { params.menu } else { 0 },
            menu: menu_handle,
            instance: params.instance,
            extra: vec![0; class_record.wnd_extra.min(4096) as usize],
            disabled: style & WS_DISABLED != 0,
            nc_dirty: true,
            text: match (&title_units, is_edit) {
                (Some(units), true) => crate::win32::unicode::wide_to_cp(if params.wide { crate::win32::unicode::ACP } else { input_code_page }, units),
                (None, true) => params.title.clone(),
                _ => Vec::new(),
            },
            // (CreateWindowExW's text whole, #668.)
            control: crate::win32::ControlState {
                wide: match &title_units {
                    Some(units) if is_edit => units.clone(),
                    _ => Vec::new(),
                },
                code_page: if is_edit && !params.wide { input_code_page } else { 0 },
                border: edit_border,
                drop_height,
                ..Default::default()
            },
            wide_created: params.wide,
            ..GuestWindow::default()
        };
        if child {
            // New child windows go to the bottom of their siblings' z-order.
            let position = shared
                .gui
                .windows
                .iter()
                .position(|w| w.parent == parent_hwnd && w.style & WS_CHILD != 0)
                .unwrap_or(shared.gui.windows.len());
            shared.gui.windows.insert(position, window);
        } else {
            shared.gui.windows.push(window);
            if shared.gui.main_hwnd == 0 && style & WS_CAPTION == WS_CAPTION {
                shared.gui.main_hwnd = hwnd;
            }
        }
        if !child {
            ensure_surface(&mut shared, hwnd);
            // (A menu bar too narrow for its items: its rows, #897.)
            crate::win32::menu::sync_bar_rows(&mut shared, hwnd);
        }
        hwnd
    };
    // Other processes' GetWindowThreadProcessId names this thread (#111).
    let thread = memory.current_thread();
    if thread != 0 {
        crate::win32::kobj::with(|k| k.set_window_thread(hwnd, thread));
    }
    // Other processes' FindWindow finds a top-level window (#120).
    if !child {
        let window = crate::win32::kobj::TopLevel {
            hwnd,
            pid: ctx.shared.borrow().pid,
            class: class_record.name.clone(),
            // (A W caller's title whole, #677.)
            title: ctx.shared.borrow().gui.window(hwnd).map(|w| w.title.clone()).unwrap_or_default(),
            message_only: parent == HWND_MESSAGE,
            owned: owner != 0 && parent != HWND_MESSAGE,
        };
        crate::win32::kobj::with(|k| k.add_top_level(window));
    }
    // The process's first window loads the theme: IsAppThemed is 1 from
    // its WM_NCCREATE on (theme1082, #1082).
    crate::win32::uxtheme::window_made(ctx);

    // CREATESTRUCT in guest memory, in the process's layout, followed by
    // the CBT_CREATEWND that points to it.
    let cs = scratch(ctx, 112);
    let cs_view = crate::win32::x64::View::new(memory, &crate::win32::x64::CREATESTRUCT, cs);
    let fields = [
        params.param,
        params.instance,
        if child { params.menu } else { menu_handle },
        parent,
        height as u32,
        width as u32,
        y as u32,
        x as u32,
        style,
        params.title_va,
        params.class_va,
        ex_style,
    ];
    for (index, value) in fields.iter().enumerate() {
        cs_view.set(memory, index, *value);
    }
    // lpCreateParams: a 64-bit program's pointer whole (#283).
    cs_view.set_wide(memory, 0, crate::win32::x64::whole(ctx, params.param));

    // WH_CBT HCBT_CREATEWND lets MFC subclass the window before WM_NCCREATE.
    let cbt = cs + crate::win32::x64::CREATESTRUCT.size(memory.ptr_size() == 8);
    let cbt_view = crate::win32::x64::View::new(memory, &crate::win32::x64::CBT_CREATEWND, cbt);
    cbt_view.set(memory, 0, cs);
    cbt_view.set(memory, 1, 0);
    if let Some(result) = call_hooks(ctx, memory, WH_CBT, HCBT_CREATEWND, hwnd, cbt) {
        if result != 0 {
            destroy_window_record(ctx, hwnd);
            free_scratch(ctx, cs);
            return 0;
        }
    }
    if memory.stopping() {
        free_scratch(ctx, cs);
        return 0;
    }
    // The styles it has from WM_NCCREATE on, CREATESTRUCT still saying
    // what was asked (#953).
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        (window.style, window.ex_style) = made_styles(window.style, window.ex_style);
    }

    // Its size, held between its track sizes: WM_GETMINMAXINFO is the
    // first message of a window with a sizing frame or neither WS_POPUP
    // nor WS_CHILD, after the hook; CREATESTRUCT still says the size
    // asked for (#925).
    if let Some((min, max)) = ask_min_max(ctx, memory, hwnd) {
        let mut shared = ctx.shared.borrow_mut();
        let resized = shared.gui.window_mut(hwnd).is_some_and(|window| {
            let frames = 2 * frame_width(window.style, window.ex_style);
            let held = held_size((window.width, window.height), min, max, (frames, frames));
            let resized = held != (window.width, window.height);
            (window.width, window.height) = held;
            resized
        });
        if resized && !child {
            ensure_surface(&mut shared, hwnd);
            crate::win32::menu::sync_bar_rows(&mut shared, hwnd);
        }
    }
    if memory.stopping() || !is_window(ctx, hwnd) {
        free_scratch(ctx, cs);
        return 0;
    }
    if send(ctx, memory, hwnd, WM_NCCREATE, 0, cs) == 0 {
        send(ctx, memory, hwnd, WM_NCDESTROY, 0, 0);
        destroy_window_record(ctx, hwnd);
        free_scratch(ctx, cs);
        return 0;
    }
    calc_nc_size(ctx, memory, hwnd);
    if send(ctx, memory, hwnd, WM_CREATE, 0, cs) as i32 == -1 {
        destroy_window(ctx, memory, hwnd);
        free_scratch(ctx, cs);
        return 0;
    }
    free_scratch(ctx, cs);
    if !is_window(ctx, hwnd) {
        return 0;
    }
    // Its first WM_SIZE and WM_MOVE: a child's and a WS_POPUP window's
    // here; an overlapped window's (neither) when ShowWindow first shows
    // it, `show_window_as`. (#860: Windows Server 2022 and 2025, run
    // 50366315121.)
    if sized_when_made(style) {
        let (cw, ch) = {
            let shared = ctx.shared.borrow();
            shared.gui.window(hwnd).map(client_size).unwrap_or((0, 0))
        };
        send(ctx, memory, hwnd, WM_SIZE, 0, make_long(cw, ch));
        // (Where its client area starts, in a mirrored parent in device
        // units: #822.)
        let (x, y) = client_move_point(&ctx.shared.borrow().gui, hwnd).unwrap_or((x, y));
        send(ctx, memory, hwnd, WM_MOVE, 0, make_long(x, y));
    }
    if child && ex_style & WS_EX_NOPARENTNOTIFY == 0 {
        let id = params.menu;
        send(
            ctx,
            memory,
            parent,
            WM_PARENTNOTIFY,
            make_long(WM_CREATE as i32, id as i32),
            hwnd,
        );
    }
    if style & WS_MAXIMIZE != 0 {
        show_window(ctx, memory, hwnd, 3);
    } else if style & WS_VISIBLE != 0 {
        show_window(ctx, memory, hwnd, 5);
    }
    hwnd
}

/// The geometry of another process's window (None: one of ours, or not
/// a window).
fn foreign_geometry(ctx: &ApiContext, hwnd: u32) -> Option<crate::win32::embed::Geometry> {
    crate::win32::xmsg::other_process(ctx, hwnd)?;
    crate::win32::embed::geometry_of(hwnd)
}

pub fn is_window(ctx: &ApiContext, hwnd: u32) -> bool {
    hwnd == DESKTOP_HWND || ctx.shared.borrow().gui.window(hwnd).is_some()
}

/// Whether `hwnd` names no window at all: not one of this process, not
/// another process's, not the desktop, and not HWND_BROADCAST (0xFFFF,
/// or -1 as Windows also takes it).
pub fn names_no_window(ctx: &ApiContext, hwnd: u32) -> bool {
    hwnd != HWND_BROADCAST && hwnd != u32::MAX && !is_window(ctx, hwnd) && crate::win32::xmsg::other_process(ctx, hwnd).is_none()
}

/// The process and thread a window belongs to ((0, 0): no such window).
/// Another process's window is known by its process only (its thread is
/// given as 1, the first).
pub fn window_owner(ctx: &ApiContext, hwnd: u32) -> (u32, u32) {
    let shared = ctx.shared.borrow();
    if let Some(window) = shared.gui.window(hwnd) {
        let thread = if window.thread == 0 { shared.main_thread } else { window.thread };
        return (shared.pid, thread);
    }
    if hwnd == DESKTOP_HWND {
        return (shared.pid, shared.main_thread);
    }
    let me = shared.pid;
    drop(shared);
    // The thread that made it (#111), as its process noted it; thread ids
    // are system-wide (`tid`).
    match crate::win32::kobj::with(|k| k.window_process(hwnd).filter(|&pid| pid != me && k.running(pid)).map(|pid| (pid, k.window_thread(hwnd)))) {
        Some((pid, thread)) => (pid, thread.unwrap_or_else(|| crate::win32::tid::first_thread(pid))),
        None => (0, 0),
    }
}

/// For tests: [`destroy_window_record`].
#[cfg(test)]
pub fn testing_destroy_window_record(ctx: &ApiContext, hwnd: u32) {
    destroy_window_record(ctx, hwnd);
}

fn destroy_window_record(ctx: &ApiContext, hwnd: u32) {
    crate::win32::kobj::remove_window(hwnd);
    let mut shared = ctx.shared.borrow_mut();
    forget_messages(&mut shared.gui, hwnd);
    shared.gui.windows.retain(|w| w.hwnd != hwnd);
    shared.gdi.surfaces.remove(&hwnd);
    shared.gdi.layers.retain(|&top, layer| top != hwnd && layer.window != hwnd);
    shared.gui.timers.retain(|t| t.hwnd != hwnd);
    // The caret it owns goes with it, as on Windows (#630).
    end_caret(&mut shared.gui, hwnd);
    // Its notification-area icons go with it.
    shared.gui.forget_tray_window(hwnd);
    shared.gui.mark_dirty();
}

/// Thread `thread` ended (#856): its windows are destroyed, as measured
/// on Windows (scripts/windows-oracle/threadend.c, testdata/
/// threadend-windows.txt; the same for a thread that returns, calls
/// ExitThread or is ended with TerminateThread). No window of the thread
/// gets a message (no WM_DESTROY, no WM_NCDESTROY, and no WM_PARENTNOTIFY
/// for its child of another thread's window): they are gone at once, the
/// messages posted to them with them. Another thread's child of one of
/// them gets WM_NCDESTROY alone, when its own thread next looks for
/// messages, and is gone then; another thread's popup one of them owned
/// stays, owned by nobody. The hooks the thread set go (and those set for
/// it), its timers, the caret, the capture and the focus if they were
/// its windows'; when its window was the active one, another is
/// activated by that window's own thread when it next looks. Senders
/// waiting for its windows are let go (`cross`), and what it was sending
/// is taken back.
pub fn thread_ended(ctx: &ApiContext, thread: u32) {
    let pid = ctx.shared.borrow().pid;
    let (own, orphans, senders, afar) = {
        let mut shared = ctx.shared.borrow_mut();
        let main = shared.main_thread;
        let gui = &mut shared.gui;
        let of_thread = |w: &GuestWindow| w.thread == thread || (w.thread == 0 && thread == main);
        let own: Vec<u32> = gui.windows.iter().filter(|w| of_thread(w)).map(|w| w.hwnd).collect();
        let mut afar: Vec<u64> = Vec::new();
        // Hooks: its own are gone (UnhookWindowsHookEx: no such hook);
        // one being called goes when it returns (#793).
        let running: Vec<u32> = gui.running_hooks.iter().map(|r| r.handle).collect();
        let mut dead = Vec::new();
        gui.hooks.retain_mut(|h| {
            if h.owner == thread && h.thread != thread {
                if running.contains(&h.handle) {
                    h.proc_va = 0;
                    return true;
                }
                return false;
            }
            if h.thread == thread && h.thread != 0 {
                if h.owner != thread {
                    dead.push(h.handle);
                }
                return false;
            }
            true
        });
        gui.dead_hooks.extend(dead);
        gui.timers.retain(|t| t.thread != thread || t.thread == 0);
        gui.thread_posted.retain(|(t, _)| *t != thread);
        // Other processes' messages it was carrying out, or was to
        // (#857): their senders are told that nothing answers.
        afar.extend(gui.receiving.iter().filter(|r| r.thread == thread && r.remote != 0).map(|r| r.remote));
        afar.extend(gui.sent.iter().filter(|s| s.remote != 0 && s.from == 0 && own.contains(&s.hwnd)).map(|s| s.remote));
        gui.sent.retain(|s| !(s.remote != 0 && s.from == 0 && own.contains(&s.hwnd)));
        // (Its own SendMessageCallback ones to other processes.)
        gui.sent.retain(|s| !(s.remote != 0 && s.from == thread));
        gui.receiving.retain(|r| r.thread != thread);
        // What it was sending: one not begun is not delivered, one being
        // carried out goes on (ISMEX_REPLIED).
        let sending: Vec<u64> = gui.sent.iter().filter(|s| s.from == thread && s.remote == 0).map(|s| s.id).collect();
        gui.sent.retain(|s| !(sending.contains(&s.id) && !s.taken));
        gui.sent.retain(|s| !(s.from == thread && s.remote == 0 && s.taken && (s.notify || s.callback.is_some())));
        for receiving in gui.receiving.iter_mut().filter(|r| sending.contains(&r.id)) {
            receiving.flags |= ISMEX_REPLIED;
        }
        // What was sent to its windows without waiting goes; who waits
        // is woken and finds the thread gone (`cross`).
        gui.sent.retain(|s| !(s.to == thread && s.remote == 0 && (s.notify || s.callback.is_some()) && !s.destroys));
        let senders: Vec<u32> = gui.sent.iter().filter(|s| s.to == thread && s.remote == 0).map(|s| s.from).collect();
        if own.is_empty() {
            (own, Vec::new(), senders, afar)
        } else {
            // Other threads' windows inside its windows (deepest first),
            // and other threads' popups its windows own.
            let mut orphans: Vec<(u32, u32)> = Vec::new();
            let mut stack: Vec<u32> = own.clone();
            while let Some(parent) = stack.pop() {
                for kid in gui.windows.iter().filter(|w| w.parent == parent && w.style & WS_CHILD != 0) {
                    if !own.contains(&kid.hwnd) && !orphans.iter().any(|(h, _)| *h == kid.hwnd) {
                        orphans.push((kid.hwnd, if kid.thread == 0 { main } else { kid.thread }));
                        stack.push(kid.hwnd);
                    }
                }
            }
            orphans.reverse();
            for window in gui.windows.iter_mut() {
                if own.contains(&window.owner) && !own.contains(&window.hwnd) {
                    window.owner = 0;
                }
                if orphans.iter().any(|(h, _)| *h == window.hwnd) {
                    window.visible = false;
                }
            }
            (own, orphans, senders, afar)
        }
    };
    for id in afar {
        crate::win32::xmsg::receiver_gone(ctx, id);
    }
    // (What it sent to other processes and waited for.)
    let pending: Vec<crate::win32::xmsg::Pending> = {
        let mut shared = ctx.shared.borrow_mut();
        let (gone, kept) = std::mem::take(&mut shared.gui.remote_sends).into_iter().partition(|p| p.thread == thread);
        shared.gui.remote_sends = kept;
        gone
    };
    for sent in pending {
        crate::win32::xmsg::abandon(sent.target, sent.id);
    }
    for from in senders {
        crate::win32::sync::wake(ctx, sent_wake_key(from), true);
    }
    if own.is_empty() {
        return;
    }
    if std::env::var_os("OTW_TRACE_THREADS").is_some() || std::env::var_os("OTW_TRACE_MSG").is_some() {
        eprintln!("[thread] thread {thread} ended: its windows {own:x?} are destroyed");
    }
    // The window activated in place of one of its windows.
    let next = {
        let shared = ctx.shared.borrow();
        let gui = &shared.gui;
        let active = gui.active_hwnd;
        if active != 0 && (own.contains(&active) || own.iter().any(|&h| is_descendant(gui, active, h))) {
            Some(other_window_but(gui, &own, &orphans))
        } else {
            None
        }
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        let gui = &mut shared.gui;
        let inside = |gui: &GuiState, hwnd: u32| hwnd != 0 && (own.contains(&hwnd) || own.iter().any(|&h| is_descendant(gui, hwnd, h)));
        if inside(gui, gui.capture) {
            gui.capture = 0;
        }
        if inside(gui, gui.focus_hwnd) {
            gui.focus_hwnd = 0;
        }
        if own.contains(&gui.main_hwnd) {
            gui.main_hwnd = 0;
        }
        if let Some(next) = next {
            gui.active_hwnd = 0;
            gui.pending_activate = next;
            gui.pending_restore = false;
        }
        if gui.pending_activate.is_some_and(|h| own.contains(&h)) {
            gui.pending_activate = None;
        }
        // Another thread's child gets its WM_NCDESTROY from its thread.
        for &(hwnd, to) in &orphans {
            gui.next_sent += 1;
            let id = gui.next_sent;
            gui.sent.push(crate::win32::SentMessage { id, from: 0, to, hwnd, message: WM_NCDESTROY, notify: true, destroys: true, ..Default::default() });
        }
    }
    for &hwnd in &own {
        crate::win32::clipboard::owner_window_gone(ctx, hwnd);
        let top = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & WS_CHILD == 0);
        destroy_window_record(ctx, hwnd);
        if top {
            crate::win32::foreground::window_gone(pid, hwnd);
        }
    }
    if !orphans.is_empty() || next.is_some() {
        crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
    }
}

/// The topmost window that can be activated and is none of `own` nor of
/// `orphans` (see [`thread_ended`]).
fn other_window_but(gui: &GuiState, own: &[u32], orphans: &[(u32, u32)]) -> Option<u32> {
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    gui.windows
        .iter()
        .rev()
        .find(|w| {
            !own.contains(&w.hwnd)
                && !orphans.iter().any(|(o, _)| *o == w.hwnd)
                && (w.parent == 0 || w.style & WS_CHILD == 0)
                && w.visible
                && !w.minimized
                && !w.disabled
                && w.ex_style & WS_EX_NOACTIVATE == 0
                && w.class != "#32768"
        })
        .map(|w| w.hwnd)
}

/// A destroyed window's messages leave its thread's queue, as Windows
/// takes them out (#445; `scripts/windows-oracle/deadqueue.c`): what was
/// posted to it, the WM_CHAR a TranslateMessage queued for it. No thread's
/// GetMessage or PeekMessage gets them afterwards. Keyboard input already
/// routed to it goes where Windows routes a key at the time it is taken:
/// the focus, else the active window, else nowhere (a key-up whose
/// key-down closed the form is lost).
fn forget_messages(gui: &mut GuiState, hwnd: u32) {
    gui.posted.retain(|m| m.hwnd != hwnd);
    gui.pending_chars.retain(|m| m.hwnd != hwnd);
    if !gui.queue.iter().any(|m| m.hwnd == hwnd) {
        return;
    }
    let keys_to = [gui.focus_hwnd, gui.active_hwnd]
        .into_iter()
        .find(|&h| h != 0 && h != hwnd && gui.window(h).is_some() && !is_descendant(gui, h, hwnd));
    gui.queue.retain_mut(|m| {
        if m.hwnd != hwnd {
            return true;
        }
        match keys_to {
            Some(to) if (WM_KEYDOWN..=WM_SYSKEYUP).contains(&m.message) => {
                m.hwnd = to;
                true
            }
            _ => false,
        }
    });
}

pub fn destroy_window(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
) -> bool {
    let info = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map(|w| {
            (
                w.parent,
                w.style,
                Rect::sized(w.x, w.y, w.width, w.height),
                w.visible,
                w.id,
            )
        })
    };
    let Some((parent, style, rect, visible, id)) = info else {
        return false;
    };
    let child = style & WS_CHILD != 0;
    if child {
        let ex = ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.ex_style)
            .unwrap_or(0);
        if ex & WS_EX_NOPARENTNOTIFY == 0 {
            send(
                ctx,
                memory,
                parent,
                WM_PARENTNOTIFY,
                make_long(WM_DESTROY as i32, id as i32),
                hwnd,
            );
        }
    }
    if visible {
        // A shown child that has the focus (or holds it) hands it to its
        // parent as it is hidden, as ShowWindow(SW_HIDE) does: a key-up
        // after the key-down that destroyed a control goes to the parent
        // (#445). A child of a window being destroyed is not shown by then.
        let focus_to_parent = child && {
            let gui = &ctx.shared.borrow().gui;
            is_visible_chain(gui, hwnd) && (gui.focus_hwnd == hwnd || is_descendant(gui, gui.focus_hwnd, hwnd))
        };
        if focus_to_parent {
            set_focus(ctx, memory, parent);
        }
        // A window on show is hidden before its WM_DESTROY, and told:
        // a child WM_SHOWWINDOW, and any window WM_WINDOWPOSCHANGING
        // (zeros, 0x0097) and WM_WINDOWPOSCHANGED (its rectangle,
        // 0x1897); WM_DESTROY finds it hidden. The active window then
        // hands the activation on (it gets WM_NCACTIVATE and WM_ACTIVATE,
        // the other window WM_WINDOWPOSCHANGING, WM_WINDOWPOSCHANGED and
        // its own), still before WM_DESTROY. (#860: Windows Server 2022
        // and 2025, run 50366315121.)
        // (The children of a window being destroyed, which is hidden
        // by then, go with none of these.)
        let told = is_visible_chain(&ctx.shared.borrow().gui, hwnd);
        if child && told {
            send(ctx, memory, hwnd, WM_SHOWWINDOW, 0, 0);
        }
        let wp = scratch(ctx, 48);
        let view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
        if told {
            for (index, value) in [hwnd, 0, 0, 0, 0, 0, 0x97].iter().enumerate() {
                view.set(memory, index, *value);
            }
            send(ctx, memory, hwnd, WM_WINDOWPOSCHANGING, 0, wp);
        }
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            window.visible = false;
        }
        if child {
            invalidate_parent_area(&mut ctx.shared.borrow_mut().gui, parent, rect);
        }
        let device = {
            let shared = ctx.shared.borrow();
            shared.gui.window(hwnd).map(|w| (rtl::device_left(&shared.gui, w), w.y, w.width, w.height))
        };
        if let (true, Some((x, y, w, h))) = (told, device) {
            for (index, value) in [hwnd, 0, x as u32, y as u32, w as u32, h as u32, 0x1897].iter().enumerate() {
                view.set(memory, index, *value);
            }
            send(ctx, memory, hwnd, WM_WINDOWPOSCHANGED, 0, wp);
        }
        free_scratch(ctx, wp);
        if !is_window(ctx, hwnd) {
            return true;
        }
        if !child && ctx.shared.borrow().gui.active_hwnd == hwnd {
            let next = {
                let shared = ctx.shared.borrow();
                let owner = shared.gui.window(hwnd).map_or(0, |w| w.owner);
                other_window(&shared.gui, hwnd, owner)
            };
            if let Some(next) = next {
                activate_told(ctx, memory, next, 1, PosTold::Both);
            }
            if !is_window(ctx, hwnd) {
                return true;
            }
        }
    }
    // Owned popups are destroyed first (once the window is hidden).
    let owned: Vec<u32> = {
        let shared = ctx.shared.borrow();
        shared
            .gui
            .windows
            .iter()
            .filter(|w| w.owner == hwnd && w.style & WS_CHILD == 0)
            .map(|w| w.hwnd)
            .collect()
    };
    for popup in owned {
        destroy_window(ctx, memory, popup);
    }
    if !is_window(ctx, hwnd) {
        return true;
    }
    // WM_DESTROY to the window and then to every window inside it, a
    // parent before its children and the children front to back; then
    // WM_NCDESTROY to each, the children's before their parent's. The
    // windows inside get nothing else: no hiding, and their parents no
    // WM_PARENTNOTIFY (#882: Windows Server 2022 and 2025, windows-oracle
    // run 50393678413: T, H, C, G then H, G, C, T for a window T with a
    // hidden child H over a child C that has a child G).
    send_destroy(ctx, memory, hwnd);
    finish_destroy(ctx, memory, hwnd);
    true
}

/// The children of `parent` front to back: the last made is in front.
fn children_front_to_back(gui: &GuiState, parent: u32) -> Vec<u32> {
    let mut kids = children(gui, parent);
    kids.reverse();
    kids
}

/// WM_DESTROY to `hwnd`, then to its children (see [`destroy_window`]).
fn send_destroy(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if !is_window(ctx, hwnd) {
        return;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        if shared.gui.capture == hwnd {
            shared.gui.capture = 0;
        }
    }
    // The clipboard's owner renders what it promised (WM_RENDERALLFORMATS)
    // before its WM_DESTROY, as on Windows.
    crate::win32::clipboard::window_destroyed(ctx, memory, hwnd);
    send(ctx, memory, hwnd, WM_DESTROY, 0, 0);
    let kids = children_front_to_back(&ctx.shared.borrow().gui, hwnd);
    for kid in kids {
        // (A popup a child owns goes before the child, whole.)
        let owned: Vec<u32> = ctx.shared.borrow().gui.windows.iter().filter(|w| w.owner == kid && w.style & WS_CHILD == 0).map(|w| w.hwnd).collect();
        for popup in owned {
            destroy_window(ctx, memory, popup);
        }
        send_destroy(ctx, memory, kid);
    }
}

/// WM_NCDESTROY to the children of `hwnd`, then to `hwnd`, each gone
/// after its own (see [`destroy_window`]).
fn finish_destroy(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(child) = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style & WS_CHILD != 0) else {
        return;
    };
    let kids = children_front_to_back(&ctx.shared.borrow().gui, hwnd);
    for kid in kids {
        finish_destroy(ctx, memory, kid);
    }
    send(ctx, memory, hwnd, WM_NCDESTROY, 0, 0);
    let (was_active, was_focus, is_main, owner) = {
        let shared = ctx.shared.borrow();
        let focus_inside = shared.gui.focus_hwnd == hwnd
            || is_descendant(&shared.gui, shared.gui.focus_hwnd, hwnd);
        (
            shared.gui.active_hwnd == hwnd,
            focus_inside,
            shared.gui.main_hwnd == hwnd,
            shared.gui.window(hwnd).map(|w| w.owner).unwrap_or(0),
        )
    };
    destroy_window_record(ctx, hwnd);
    if !child {
        let pid = ctx.shared.borrow().pid;
        crate::win32::foreground::window_gone(pid, hwnd);
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        if was_focus {
            shared.gui.focus_hwnd = 0;
        }
        if is_main {
            shared.gui.main_hwnd = 0;
        }
        shared.gui.mark_dirty();
    }
    if was_active {
        ctx.shared.borrow_mut().gui.active_hwnd = 0;
        let next = other_window(&ctx.shared.borrow().gui, hwnd, owner);
        if let Some(next) = next {
            activate_told(ctx, memory, next, 1, PosTold::Nothing);
        }
    }
}

/// The window activated when the active window `hwnd` (owned by `owner`)
/// is hidden or destroyed (Wine's `WINPOS_ActivateOtherWindow`): its
/// owner's top-level window if that can be activated, else the topmost
/// window that can (on show, enabled, not a menu), else none. (Owned by a
/// window that is still disabled, it is not the owner: a modal dialog's
/// owner is enabled again before the dialog goes.)
pub fn other_window(gui: &GuiState, hwnd: u32, owner: u32) -> Option<u32> {
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    let can_activate = |w: &GuestWindow| {
        w.hwnd != hwnd
            && (w.parent == 0 || w.style & WS_CHILD == 0)
            && w.visible
            && !w.disabled
            && w.ex_style & WS_EX_NOACTIVATE == 0
            && w.class != "#32768"
    };
    if owner != 0 {
        let top = gui.top_level_for(owner).unwrap_or(owner);
        if gui.window(top).is_some_and(|w| can_activate(w)) {
            return Some(top);
        }
    }
    gui.windows.iter().rev().find(|w| can_activate(w) && !w.minimized).map(|w| w.hwnd)
}

/// The SetWindowPos flags of a minimize or a restore in place:
/// SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED.
const MIN_MAX_SWP: u32 = 0x0001 | 0x0002 | 0x0004 | 0x0020;

/// `ShowWindow`. Returns whether the window was previously visible.
/// A window shown or hidden gets WM_WINDOWPOSCHANGING (zeros and
/// `show_flags`) and, once it is, WM_WINDOWPOSCHANGED with its
/// rectangle, as on Windows (#844); so does a window made WS_VISIBLE.
pub fn show_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, cmd: u32) -> bool {
    show_window_as(ctx, memory, hwnd, cmd, true)
}

/// ShowWindow for SetWindowPos's SWP_SHOWWINDOW and SWP_HIDEWINDOW,
/// whose own WM_WINDOWPOSCHANGING and WM_WINDOWPOSCHANGED say it.
fn show_window_quietly(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, cmd: u32) -> bool {
    show_window_as(ctx, memory, hwnd, cmd, false)
}

/// SWP_STATECHANGED: a placement that maximizes, minimizes or restores
/// the window (WM_WINDOWPOSCHANGING says it, #996).
const SWP_STATECHANGED: u32 = 0x8000;

/// Where SW_RESTORE puts a maximized window back: where it was as it was
/// maximized (its parent's client coordinates for a child).
fn restore_rect(window: &GuestWindow) -> Option<Rect> {
    let prop = |name: &str| window.props.iter().find(|(n, _)| n == name).map(|(_, v)| *v);
    let (pos, size) = (prop("OTW_RESTORE")?, prop("OTW_RESTORE_SIZE")?);
    Some(Rect::sized(hi(pos), lo(pos), hi(size), lo(size)))
}

fn show_window_as(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, cmd: u32, tell: bool) -> bool {
    let info = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map(|w| {
            (
                w.visible,
                w.style,
                w.parent,
                Rect::sized(w.x, w.y, w.width, w.height),
                w.maximized,
                w.minimized,
            )
        })
    };
    let Some((was_visible, style, parent, rect, maximized, minimized)) = info else {
        return false;
    };
    let child = style & WS_CHILD != 0;
    let show = cmd != 0;
    // HCBT_MINMAX (#793): minimizing, maximizing or restoring, as Wine's
    // window_min_maximize; a WH_CBT hook may keep the window as it is
    // (shown, if it was to be).
    let min_max = match cmd {
        2 | 6 | 7 | 11 | 3 => Some(cmd),
        1 | 4 | 9 | 10 if minimized || maximized => Some(cmd),
        _ => None,
    };
    if min_max.is_some_and(|how| cbt_refuses(ctx, memory, HCBT_MINMAX, hwnd, how)) {
        if !was_visible {
            show_window(ctx, memory, hwnd, 5);
        }
        return was_visible;
    }
    match cmd {
        // SW_SHOWMAXIMIZED: fill the work area; a child its parent's
        // client area (#996: Windows Server 2022 and 2025, user940.c
        // `994`, run 50504955567: WM_GETMINMAXINFO given that area grown
        // by the child's frame, placed there with SWP_FRAMECHANGED |
        // SWP_STATECHANGED, WS_MAXIMIZE, show state 3; it stays so when
        // the parent is resized, and SW_RESTORE puts it back).
        3 if !maximized => {
            let (sw, sh) = ctx.shared.borrow().gui.screen;
            {
                let mut shared = ctx.shared.borrow_mut();
                if let Some(window) = shared.gui.window_mut(hwnd) {
                    window.maximized = true;
                    window.minimized = false;
                    window.props.retain(|(name, _)| name != "OTW_RESTORE" && name != "OTW_RESTORE_SIZE");
                    window.props.push((
                        "OTW_RESTORE".into(),
                        ((rect.left as u32 & 0xFFFF) << 16) | (rect.top as u32 & 0xFFFF),
                    ));
                    window.props.push((
                        "OTW_RESTORE_SIZE".into(),
                        ((rect.width() as u32 & 0xFFFF) << 16) | (rect.height() as u32 & 0xFFFF),
                    ));
                }
            }
            // (#954, run 50496517569: WM_GETMINMAXINFO, every window
            // asked; it is placed at the ptMaxPosition and ptMaxSize it
            // left, held at WM_WINDOWPOSCHANGING as any placement; a
            // window that is not WS_POPUP and then is as large as the
            // screen from its corner or above fills the work area, its
            // frame outside it.)
            let frame = frame_width(style, 0);
            let info = min_max_info(ctx, memory, hwnd).unwrap_or(MinMaxInfo {
                max_size: (sw + 2 * frame, sh + 2 * frame),
                max_position: (-frame, -frame),
                min_track: (0, 0),
                max_track: (0, 0),
            });
            if style & (WS_POPUP | WS_CHILD) == 0 {
                ctx.shared.borrow_mut().gui.fit_maximized = hwnd;
            }
            set_window_pos(
                ctx,
                memory,
                hwnd,
                0,
                info.max_position.0,
                info.max_position.1,
                info.max_size.0,
                info.max_size.1,
                if child { SWP_STATECHANGED | 0x0020 } else { 0x0004 | 0x0020 },
            );
            ctx.shared.borrow_mut().gui.fit_maximized = 0;
        }
        2 | 6 | 7 if !child => {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.minimized = true;
            }
            ctx.shared.borrow_mut().gui.mark_dirty();
            // Gone from under the pointer (#699).
            window_left_pointer(&mut ctx.shared.borrow_mut().gui, hwnd);
            // As Windows does (#683): the frame changes, and
            // WM_WINDOWPOSCHANGED (SWP_FRAMECHANGED, so the window reads its
            // new show state from GetWindowPlacement) brings WM_SIZE
            // SIZE_MINIMIZED through DefWindowProc. SW_MINIMIZE does not
            // activate it.
            if !minimized {
                set_window_pos(ctx, memory, hwnd, 0, 0, 0, 0, 0, MIN_MAX_SWP | 0x0010);
            }
            // A minimized window gives up the activation: the next top-level
            // window of the program gets it, or none does.
            let was_active = ctx.shared.borrow().gui.active_hwnd == hwnd;
            if cmd != 7 && was_active {
                let next = {
                    let shared = ctx.shared.borrow();
                    shared
                        .gui
                        .windows
                        .iter()
                        .rev()
                        .find(|w| {
                            w.hwnd != hwnd
                                && w.parent == 0
                                && w.owner == 0
                                && w.visible
                                && !w.minimized
                                && w.style & WS_CHILD == 0
                                && w.style & WS_CAPTION == WS_CAPTION
                        })
                        .map(|w| w.hwnd)
                };
                // Nor is it the foreground window any more: a dialog of the
                // shell's that comes and goes, or another program that ends,
                // does not bring it back (#698).
                let pid = ctx.shared.borrow().pid;
                crate::win32::foreground::window_gone(pid, hwnd);
                match next {
                    Some(next) => activate(ctx, memory, next, 1),
                    None => deactivate_program(ctx, memory),
                }
            }
            return was_visible;
        }
        // (A child maximized too, #996.)
        1 | 9 if (!child && minimized) || maximized => {
            // Restored from the taskbar or its button: the program may
            // refuse (WM_QUERYOPEN). A window minimized from maximized is
            // maximized again (WPF_RESTORETOMAXIMIZED).
            if minimized && send(ctx, memory, hwnd, WM_QUERYOPEN, 0, 0) == 0 {
                return was_visible;
            }
            let restore = {
                let mut shared = ctx.shared.borrow_mut();
                let window = shared.gui.window_mut(hwnd);
                window.map(|w| {
                    let to_max = w.minimized && w.maximized;
                    w.minimized = false;
                    let was_max = w.maximized && !to_max;
                    w.maximized = to_max;
                    let pos = w
                        .props
                        .iter()
                        .find(|(n, _)| n == "OTW_RESTORE")
                        .map(|(_, v)| *v);
                    let size = w
                        .props
                        .iter()
                        .find(|(n, _)| n == "OTW_RESTORE_SIZE")
                        .map(|(_, v)| *v);
                    (was_max, pos, size)
                })
            };
            if let Some((true, Some(pos), Some(size))) = restore {
                set_window_pos(
                    ctx,
                    memory,
                    hwnd,
                    0,
                    hi(pos),
                    lo(pos),
                    hi(size),
                    lo(size),
                    if child { SWP_STATECHANGED | 0x0020 } else { 0x0004 | 0x0020 },
                );
            } else {
                // Back from the taskbar in place: WM_WINDOWPOSCHANGED with
                // SWP_FRAMECHANGED (Firefox learns from it that it is no
                // longer minimized and presents again, #683), WM_SIZE
                // SIZE_RESTORED (or SIZE_MAXIMIZED) through DefWindowProc,
                // and the whole window repainted.
                set_window_pos(ctx, memory, hwnd, 0, 0, 0, 0, 0, MIN_MAX_SWP);
                invalidate_all(&mut ctx.shared.borrow_mut().gui, hwnd);
            }
        }
        _ => {}
    }
    // Shown and activated (not by SW_SHOWNA and its like).
    let already_active = !child && ctx.shared.borrow().gui.active_hwnd == hwnd;
    let activating = show && !child && !matches!(cmd, 4 | 7 | 8) && !(already_active && !was_visible);
    let mut activated = false;
    if show != was_visible {
        // (ShowWindow's alone: SetWindowPos's SWP_SHOWWINDOW and
        // SWP_HIDEWINDOW send no WM_SHOWWINDOW. #860: run 50366315121.)
        if tell {
            send(ctx, memory, hwnd, WM_SHOWWINDOW, show as u32, 0);
        }
        // (A child inside a hidden window gets WM_SHOWWINDOW alone, shown
        // or hidden, made WS_VISIBLE or by ShowWindow: #882, run
        // 50393678413.)
        let tell = tell && !(child && !is_visible_chain(&ctx.shared.borrow().gui, parent));
        let wp = if tell { scratch(ctx, 48) } else { 0 };
        // (A hidden window that is the active one already, as a dialog
        // made hidden is, is shown as a child is: 0x0057 and 0x1857.)
        let flags = show_flags(child || (show && already_active), show, if show { activating } else { already_active });
        if tell {
            let view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
            for (index, value) in [hwnd, 0, 0, 0, 0, 0, flags].iter().enumerate() {
                view.set(memory, index, *value);
            }
            send(ctx, memory, hwnd, WM_WINDOWPOSCHANGING, 0, wp);
        }
        {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(window) = shared.gui.window_mut(hwnd) {
                window.visible = show;
            }
            if show {
                invalidate_all(&mut shared.gui, hwnd);
            } else if child {
                invalidate_parent_area(&mut shared.gui, parent, rect);
            }
            shared.gui.mark_dirty();
        }
        if tell {
            // A top-level window is activated before its
            // WM_WINDOWPOSCHANGED: the window that was active is told,
            // then this one gets a second WM_WINDOWPOSCHANGING (0x0003)
            // and its WM_NCACTIVATE, WM_ACTIVATE and the focus. Its
            // WM_WINDOWPOSCHANGED says SWP_NOZORDER (0x1847) unless that
            // brought it above another window (0x1843: shown again
            // after the window activated in its place). #860: run
            // 50366315121.
            let mut raised = false;
            if activating && is_window(ctx, hwnd) {
                raised = {
                    let shared = ctx.shared.borrow();
                    let top = shared.gui.top_level_for(hwnd).unwrap_or(hwnd);
                    window_behind_another(&shared.gui, top)
                };
                activate_told(ctx, memory, hwnd, 1, PosTold::Changing);
                activated = true;
            } else if show && already_active && is_window(ctx, hwnd) {
                // (Activated while hidden, a window took neither the
                // foreground nor its place above the others: it does
                // now, with no message. IrfanView's Print Preview, which
                // sets the focus in its WM_INITDIALOG.)
                activate_told(ctx, memory, hwnd, 1, PosTold::Nothing);
            }
            let device = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).map(|w| (rtl::device_left(&shared.gui, w), w.y, w.width, w.height))
            };
            if let Some((x, y, w, h)) = device {
                let view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
                let changed = changed_flags(if raised { flags } else { flags | 0x4 }, false, false);
                for (index, value) in [hwnd, 0, x as u32, y as u32, w as u32, h as u32, changed].iter().enumerate() {
                    view.set(memory, index, *value);
                }
                send(ctx, memory, hwnd, WM_WINDOWPOSCHANGED, 0, wp);
            }
            free_scratch(ctx, wp);
        }
        // The first time ShowWindow shows an overlapped window it gets
        // its size and position (after WM_WINDOWPOSCHANGED): its first,
        // unless it was moved or sized since it was made. A child and a
        // WS_POPUP window got theirs as they were made, and SetWindowPos's
        // SWP_SHOWWINDOW sends none. (#860: run 50366315121.)
        let first_show = show && tell && !sized_when_made(style) && {
            let mut shared = ctx.shared.borrow_mut();
            match shared.gui.window_mut(hwnd) {
                Some(window) if !window.props.iter().any(|(k, _)| k == "otw_shown") => {
                    window.props.push(("otw_shown".into(), 1));
                    true
                }
                _ => false,
            }
        };
        if first_show {
            let geometry = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).map(|w| {
                    let (cw, ch) = client_size(w);
                    let (l, t, _, _) = nc_insets(w);
                    (cw, ch, rtl::device_left(&shared.gui, w) + l, w.y + t, w.maximized)
                })
            };
            if let Some((cw, ch, x, y, maximized)) = geometry {
                send(
                    ctx,
                    memory,
                    hwnd,
                    WM_SIZE,
                    if maximized { 2 } else { 0 },
                    make_long(cw, ch),
                );
                send(ctx, memory, hwnd, WM_MOVE, 0, make_long(x, y));
            }
        }
        if !show {
            if !child {
                let pid = ctx.shared.borrow().pid;
                crate::win32::foreground::window_gone(pid, hwnd);
            }
            window_left_pointer(&mut ctx.shared.borrow_mut().gui, hwnd);
            let (focus_inside, active) = {
                let shared = ctx.shared.borrow();
                (
                    shared.gui.focus_hwnd == hwnd
                        || is_descendant(&shared.gui, shared.gui.focus_hwnd, hwnd),
                    shared.gui.active_hwnd == hwnd,
                )
            };
            if focus_inside && child {
                set_focus(ctx, memory, parent);
            }
            if active && !child {
                let next = {
                    let shared = ctx.shared.borrow();
                    let owner = shared.gui.window(hwnd).map(|w| w.owner).unwrap_or(0);
                    other_window(&shared.gui, hwnd, owner)
                };
                // (The hidden window is told it is no longer active, and
                // the next gets WM_WINDOWPOSCHANGING and
                // WM_WINDOWPOSCHANGED before its WM_NCACTIVATE: #860.)
                match next {
                    Some(next) => activate_told(ctx, memory, next, 1, PosTold::Both),
                    None => ctx.shared.borrow_mut().gui.active_hwnd = 0,
                }
            }
        }
    }
    if activating && !activated {
        // (Shown by SetWindowPos: its second WM_WINDOWPOSCHANGING too.
        // A window already on show is activated as before.)
        activate_told(ctx, memory, hwnd, 1, if was_visible { PosTold::Nothing } else { PosTold::Changing });
    }
    was_visible
}

/// Whether a top-level window is one the user can see: on show and with
/// an area (a WS_VISIBLE window of size 0 x 0, such as WiX Burn's message
/// window, is not; a minimized one is, on the taskbar).
pub fn shown_to_the_user(window: &GuestWindow) -> bool {
    window.visible && window.width > 0 && window.height > 0
}

/// `SetForegroundWindow(hwnd)`: whether the window is the foreground one
/// now. As far as Windows' rules let the calling process (`foreground`),
/// its own window is activated, another process's is activated by that
/// process's thread; when they do not, nothing is activated and the
/// window's taskbar button flashes instead (#138).
pub fn set_foreground_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> bool {
    let me = ctx.shared.borrow().pid;
    if let Some(owner) = crate::win32::xmsg::other_process(ctx, hwnd) {
        if !crate::win32::kobj::with(|k| k.running(owner)) {
            ctx.shared.borrow_mut().last_error = crate::win32::xmsg::ERROR_INVALID_WINDOW_HANDLE;
            return false;
        }
        let taken = crate::win32::kobj::with(|k| k.give_foreground(me, owner, hwnd));
        crate::win32::xmsg::activate_in(ctx, memory, owner, hwnd, taken);
        return taken;
    }
    let top = ctx.shared.borrow().gui.top_level_for(hwnd);
    let Some(top) = top else {
        ctx.shared.borrow_mut().last_error = crate::win32::xmsg::ERROR_INVALID_WINDOW_HANDLE;
        return false;
    };
    if !crate::win32::kobj::with(|k| k.may_take_foreground(me)) {
        if std::env::var_os("OTW_TRACE_INPUT").is_some() {
            let fg = crate::win32::foreground::current();
            eprintln!("[input] SetForegroundWindow {top:#x} of process {me:#x} refused: the foreground is {:#x} of process {:#x}", fg.hwnd, fg.pid);
        }
        flash_window(ctx, top, true);
        return false;
    }
    activate(ctx, memory, top, 1);
    true
}

/// Start (`on`) or stop a top-level window's taskbar button flashing;
/// whether the window was active (FlashWindow's result).
pub fn flash_window(ctx: &ApiContext, hwnd: u32, on: bool) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let Some(top) = shared.gui.top_level_for(hwnd) else { return 0 };
    let was_active = shared.gui.active_hwnd == top;
    let flashing = &mut shared.gui.flashing;
    flashing.retain(|&w| w != top);
    // The window in use does not flash.
    if on && !was_active {
        flashing.push(top);
    }
    shared.gui.mark_dirty();
    was_active as u32
}

/// Activate a top-level window: z-order, WM_NCACTIVATE, WM_ACTIVATE, focus.
/// As SetActiveWindow, SetForegroundWindow, SetFocus (of a window in
/// another top-level window) and a click do (#882: Windows Server 2022
/// and 2025, windows-oracle run 50393678413, testdata/
/// frame883-windows.txt): after the window that was active is told, the
/// window gets WM_WINDOWPOSCHANGING with SWP_NOSIZE | SWP_NOMOVE
/// (0x0003), and WM_WINDOWPOSCHANGED (0x1803) if that brought it above
/// another window: not when it is hidden (a dialog made hidden, whose
/// first control takes the focus) or in front already.
pub fn activate(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, how: u32) {
    let told = {
        let shared = ctx.shared.borrow();
        let top = shared.gui.top_level_for(hwnd).unwrap_or(hwnd);
        if shared.gui.window(top).is_some_and(|w| w.visible) && window_behind_another(&shared.gui, top) {
            PosTold::Both
        } else {
            PosTold::Changing
        }
    };
    activate_told(ctx, memory, hwnd, how, told);
}

/// Whether another window on show is in front of the top-level window
/// `top`: not one it owns.
fn window_behind_another(gui: &GuiState, top: u32) -> bool {
    let owned = |w: &GuestWindow| w.hwnd == top || w.owner == top;
    gui.windows.iter().skip_while(|w| w.hwnd != top).any(|w| w.style & WS_CHILD == 0 && w.visible && !owned(w))
}

/// Which of the window position messages an activation sends the window
/// before its WM_NCACTIVATE (#860: Windows Server 2022 and 2025, run
/// 50366315121): a window being shown, or placed by SetWindowPos, gets
/// WM_WINDOWPOSCHANGING with SWP_NOSIZE | SWP_NOMOVE (0x0003), its
/// WM_WINDOWPOSCHANGED being the show's; a window activated because the
/// active one was hidden or destroyed gets that and WM_WINDOWPOSCHANGED
/// with its rectangle and 0x1803.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PosTold {
    Nothing,
    Changing,
    Both,
}

/// [`activate`], with the window position messages of `told`.
pub fn activate_told(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, how: u32, told: PosTold) {
    let top = {
        let shared = ctx.shared.borrow();
        shared.gui.top_level_for(hwnd)
    };
    let Some(top) = top else {
        return;
    };
    let previous = ctx.shared.borrow().gui.active_hwnd;
    // A WH_CBT hook may keep it from being activated (HCBT_ACTIVATE, #793):
    // CBTACTIVATESTRUCT (whether by a click, the window active now).
    if previous != top && hooked(ctx, memory, WH_CBT) {
        let cbt = scratch(ctx, 16);
        crate::win32::x64::write_struct(memory, &crate::win32::x64::CBTACTIVATESTRUCT, cbt, &[u32::from(how == 2), previous]);
        let refused = cbt_refuses(ctx, memory, HCBT_ACTIVATE, top, cbt);
        free_scratch(ctx, cbt);
        if refused {
            return;
        }
    }
    // A window on show takes the foreground too, as far as Windows' rules
    // let its process. One nobody can see never does (#135: WiX Burn's
    // "WixBurnMessageWindow" is a WS_VISIBLE popup of size 0 x 0, made by
    // its elevated engine as soon as it starts).
    let (visible, pid) = {
        let shared = ctx.shared.borrow();
        (shared.gui.window(top).is_some_and(shown_to_the_user), shared.pid)
    };
    // One the rules keep from the foreground flashes on the taskbar
    // instead, as a background program's new window does on Windows.
    let refused = visible && !crate::win32::foreground::take(pid, top);
    {
        let flashing = &mut ctx.shared.borrow_mut().gui.flashing;
        flashing.retain(|&w| w != top);
        if refused {
            flashing.push(top);
        }
    }
    // Bring the window and its owned popups to the top of the z-order.
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(index) = shared.gui.windows.iter().position(|w| w.hwnd == top) {
            let window = shared.gui.windows.remove(index);
            shared.gui.windows.push(window);
        }
        let owned: Vec<u32> = shared
            .gui
            .windows
            .iter()
            .filter(|w| w.owner == top && w.style & WS_CHILD == 0)
            .map(|w| w.hwnd)
            .collect();
        for popup in owned {
            if let Some(index) = shared.gui.windows.iter().position(|w| w.hwnd == popup) {
                let window = shared.gui.windows.remove(index);
                shared.gui.windows.push(window);
            }
        }
        // Topmost windows stay above.
        let topmost: Vec<u32> = shared
            .gui
            .windows
            .iter()
            .filter(|w| w.ex_style & WS_EX_TOPMOST != 0 && w.parent == 0)
            .map(|w| w.hwnd)
            .collect();
        for hwnd in topmost {
            if let Some(index) = shared.gui.windows.iter().position(|w| w.hwnd == hwnd) {
                let window = shared.gui.windows.remove(index);
                shared.gui.windows.push(window);
            }
        }
        shared.gui.mark_dirty();
    }
    if previous == top {
        return;
    }
    if previous != 0 && is_window(ctx, previous) {
        send(ctx, memory, previous, WM_NCACTIVATE, 0, 0);
        send(ctx, memory, previous, WM_ACTIVATE, 0, top);
    }
    if told != PosTold::Nothing {
        let wp = scratch(ctx, 48);
        let view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
        for (index, value) in [top, 0, 0, 0, 0, 0, 0x3].iter().enumerate() {
            view.set(memory, index, *value);
        }
        send(ctx, memory, top, WM_WINDOWPOSCHANGING, 0, wp);
        let rect = ctx.shared.borrow().gui.window(top).map(|w| (w.x, w.y, w.width, w.height));
        if let (PosTold::Both, Some((x, y, w, h))) = (told, rect) {
            for (index, value) in [top, 0, x as u32, y as u32, w as u32, h as u32, changed_flags(0, false, false)].iter().enumerate() {
                view.set(memory, index, *value);
            }
            send(ctx, memory, top, WM_WINDOWPOSCHANGED, 0, wp);
        }
        free_scratch(ctx, wp);
        if !is_window(ctx, top) {
            return;
        }
    }
    ctx.shared.borrow_mut().gui.active_hwnd = top;
    if previous == 0 {
        send(ctx, memory, top, WM_ACTIVATEAPP, 1, 0);
    }
    send(ctx, memory, top, WM_NCACTIVATE, 1, 0);
    let minimized = ctx
        .shared
        .borrow()
        .gui
        .window(top)
        .map(|w| w.minimized)
        .unwrap_or(false);
    send(
        ctx,
        memory,
        top,
        WM_ACTIVATE,
        make_long(how as i32, minimized as i32),
        previous,
    );
    // DefWindowProc sets focus on activation; make sure focus is inside.
    let focus = ctx.shared.borrow().gui.focus_hwnd;
    let inside = {
        let shared = ctx.shared.borrow();
        focus == top || is_descendant(&shared.gui, focus, top)
    };
    // A disabled window too: an owner that a modal dialog (or the
    // program, as Qt does with WS_DISABLED) still disables when the
    // dialog goes takes the activation and the focus (#136).
    if !inside && is_window(ctx, top) && ctx.shared.borrow().gui.active_hwnd == top {
        focus_window(ctx, memory, top);
    }
}

/// This program lost the foreground to another one: its active window
/// becomes inactive and loses the focus, as with WM_ACTIVATEAPP(FALSE).
pub fn deactivate_program(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    let previous = ctx.shared.borrow().gui.active_hwnd;
    if previous == 0 || !is_window(ctx, previous) {
        return;
    }
    send(ctx, memory, previous, WM_NCACTIVATE, 0, 0);
    send(ctx, memory, previous, WM_ACTIVATE, 0, 0);
    send(ctx, memory, previous, WM_ACTIVATEAPP, 0, 0);
    let focus = ctx.shared.borrow().gui.focus_hwnd;
    if focus != 0 {
        send(ctx, memory, focus, WM_KILLFOCUS, 0, 0);
    }
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.focus_hwnd = 0;
    shared.gui.active_hwnd = 0;
    // Its frame is drawn again as inactive.
    if let Some(window) = shared.gui.window_mut(previous) {
        window.nc_dirty = true;
    }
    shared.gui.mark_dirty();
}

/// CreateCaret: `hwnd` owns the system caret now, `width` by `height`
/// pixels (0: a pixel), at its client area's origin, hidden until
/// ShowCaret. `bitmap` is its look (#630): NULL a solid block, 1 grey,
/// else a bitmap's pixels (its size, not `width` and `height`).
pub fn create_caret(ctx: &ApiContext, hwnd: u32, bitmap: u32, width: i32, height: i32) {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let (look, width, height) = match bitmap {
        0 => (caret::Look::Solid, width.max(1), height.max(1)),
        1 => (caret::Look::Grey, width.max(1), height.max(1)),
        handle => match shared.gdi.objects.get(&handle) {
            Some(gdi::GdiObject::Bitmap(b)) if b.surface.width > 0 && b.surface.height > 0 => {
                let mono = b.surface.is_mono();
                let pixels = b.surface.pixels.iter().map(|&p| if mono && p & 0xFF_FFFF != 0 { 0xFF_FFFF } else { p & 0xFF_FFFF }).collect();
                (caret::Look::Bitmap { width: b.surface.width, height: b.surface.height, pixels: std::sync::Arc::new(pixels) }, b.surface.width, b.surface.height)
            }
            _ => (caret::Look::Solid, width.max(1), height.max(1)),
        },
    };
    let gui = &mut shared.gui;
    let was_shown = gui.caret.5;
    gui.caret = (hwnd, 0, 0, width, height, false);
    gui.caret_hides = 1;
    gui.caret_look = look;
    // The user's blink time (#655; what SetCaretBlinkTime set this
    // session goes over it as the caret is drawn).
    gui.caret_blink = caret::user_blink_ms("HKEY_CURRENT_USER");
    gui.caret_since = caret::now_us();
    gui.caret_paint = 0;
    if was_shown {
        gui.mark_layer_dirty();
    }
}

/// ShowCaret (`show`) or HideCaret of `hwnd`'s caret (0: whichever
/// window has it): false when the caret is another window's or there is
/// none. Hiding counts: it shows again after as many ShowCarets. Shown
/// again, it begins its blink on.
pub fn show_caret(ctx: &ApiContext, hwnd: u32, show: bool) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    if gui.caret.0 == 0 || (hwnd != 0 && hwnd != gui.caret.0) {
        return false;
    }
    if show {
        if gui.caret_hides == 0 {
            return true;
        }
        gui.caret_hides -= 1;
    } else {
        gui.caret_hides += 1;
    }
    let shown = gui.caret_hides == 0;
    if shown != gui.caret.5 {
        gui.caret.5 = shown;
        gui.caret_since = caret::now_us();
        gui.mark_layer_dirty();
    }
    true
}

/// SetCaretPos: the caret moves (in its window's client area) and begins
/// its blink on, as Windows' does; false without a caret.
pub fn set_caret_pos(ctx: &ApiContext, x: i32, y: i32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    if gui.caret.0 == 0 {
        return false;
    }
    if (gui.caret.1, gui.caret.2) != (x, y) {
        gui.caret.1 = x;
        gui.caret.2 = y;
        gui.caret_since = caret::now_us();
        if gui.caret.5 {
            gui.mark_layer_dirty();
        }
    }
    true
}

/// DestroyCaret; `hwnd` non-zero: only if that window has it (a control
/// losing the focus gives up its own caret, not another's).
pub fn destroy_caret(ctx: &ApiContext, hwnd: u32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    end_caret(&mut shared.gui, hwnd)
}

fn end_caret(gui: &mut GuiState, hwnd: u32) -> bool {
    if gui.caret.0 == 0 || (hwnd != 0 && gui.caret.0 != hwnd) {
        return false;
    }
    if gui.caret.5 {
        gui.mark_layer_dirty();
    }
    gui.caret = (0, 0, 0, 0, 0, false);
    gui.caret_hides = 0;
    gui.caret_look = caret::Look::Solid;
    gui.caret_paint = 0;
    true
}

pub fn set_focus(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let previous = ctx.shared.borrow().gui.focus_hwnd;
    if hwnd == previous {
        return previous;
    }
    if hwnd != 0 {
        let (top, disabled) = {
            let shared = ctx.shared.borrow();
            (
                shared.gui.top_level_for(hwnd),
                shared.gui.window(hwnd).map(|w| w.disabled).unwrap_or(true),
            )
        };
        let Some(top) = top else {
            return 0;
        };
        if disabled {
            return 0;
        }
        // A WH_CBT hook may keep the focus where it is (HCBT_SETFOCUS,
        // #793).
        if cbt_refuses(ctx, memory, HCBT_SETFOCUS, hwnd, previous) {
            return 0;
        }
        if ctx.shared.borrow().gui.active_hwnd != top {
            activate(ctx, memory, top, 1);
            if ctx.shared.borrow().gui.focus_hwnd == hwnd {
                return previous;
            }
        }
    } else if cbt_refuses(ctx, memory, HCBT_SETFOCUS, 0, previous) {
        return 0;
    }
    focus_window(ctx, memory, hwnd)
}

/// Move the focus to `hwnd` (0: none): WM_KILLFOCUS, WM_SETFOCUS. Unlike
/// `SetFocus` it takes a disabled window: activation gives the window
/// activated the focus whether or not it is enabled, as Windows' does
/// (Wine's `set_focus_window` from `set_active_window`). Returns the window
/// that had it.
fn focus_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let previous = ctx.shared.borrow().gui.focus_hwnd;
    if hwnd == previous {
        return previous;
    }
    ctx.shared.borrow_mut().gui.focus_hwnd = hwnd;
    {
        // Themed client edges show the focus: both controls' frames again.
        let mut shared = ctx.shared.borrow_mut();
        if shared.uxtheme.themed {
            for changed in [previous, hwnd] {
                if let Some(window) = shared.gui.window_mut(changed) {
                    if window.ex_style & WS_EX_CLIENTEDGE != 0 && window.style & WS_CHILD != 0 {
                        window.nc_dirty = true;
                    }
                }
            }
        }
    }
    if std::env::var_os("OTW_TRACE_INPUT").is_some() {
        let class = ctx.shared.borrow().gui.window(hwnd).map(|w| w.class.clone()).unwrap_or_default();
        eprintln!("[input] focus {previous:#x} -> {hwnd:#x} {class:?} (thread {})", memory.current_thread());
    }
    if previous != 0 && is_window(ctx, previous) {
        send(ctx, memory, previous, WM_KILLFOCUS, hwnd, 0);
    }
    if hwnd != 0 && ctx.shared.borrow().gui.focus_hwnd == hwnd {
        send(ctx, memory, hwnd, WM_SETFOCUS, previous, 0);
    }
    ctx.shared.borrow_mut().gui.mark_dirty();
    previous
}

/// `SetWindowPos` core. Coordinates are parent-client (child) or screen.
#[allow(clippy::too_many_arguments)]
/// A drop-down combo box's window is its edit field only: the height it is
/// given sets how far its list drops down. The field is as high as the
/// combo's font (#569): `hwnd` 0 is one being made, in the System font
/// until WM_SETFONT.
fn closed_combo_height(ctx: &ApiContext, hwnd: u32, combo: bool, style: u32) -> Option<i32> {
    const CBS_DROPDOWN: u32 = 2;
    (combo && style & 3 >= CBS_DROPDOWN).then(|| crate::win32::controls::combo_closed_height(ctx, hwnd))
}

/// A window of class `class`, whose procedure is `class_proc`, is a combo
/// box: a ComboBox, or a class a program made from it with the combo's
/// procedure (WinForms' superclass `WindowsForms10.COMBOBOX.app...`, #557).
fn combo_class(ctx: &ApiContext, class: &str, class_proc: u32) -> bool {
    crate::win32::controls::is_combo_class(class) || ctx.procs.get(&class_proc).is_some_and(|name| name == "OTW_ComboBoxProc")
}

/// The widest and tallest a window is: SetWindowPos and CreateWindowEx
/// clamp a size to 32767, as Windows (and Wine's `fixup_flags`) do. A
/// window's size was any i32 the program gave (#350).
pub const WINDOW_SIZE_LARGEST: i32 = 32767;

/// WM_WINDOWPOSCHANGED's flags: the ones the window was placed with,
/// SWP_NOMOVE and SWP_NOSIZE where it did not move or change size, and
/// SWP_NOCLIENTSIZE (0x800) and SWP_NOCLIENTMOVE (0x1000) where its
/// client area did not (#844: a child moved alone says 0x0805 for the
/// caller's SWP_NOZORDER, sized alone 0x1006, shown 0x1857; Windows
/// Server 2022 and 2025, run 50324295889).
pub fn changed_flags(flags: u32, moved: bool, sized: bool) -> u32 {
    const SWP_NOSIZE: u32 = 0x1;
    const SWP_NOMOVE: u32 = 0x2;
    const SWP_NOCLIENTSIZE: u32 = 0x800;
    const SWP_NOCLIENTMOVE: u32 = 0x1000;
    flags | if moved { 0 } else { SWP_NOMOVE | SWP_NOCLIENTMOVE } | if sized { 0 } else { SWP_NOSIZE | SWP_NOCLIENTSIZE }
}

/// ShowWindow's own WM_WINDOWPOSCHANGING flags (#844, run 50324295889;
/// #860, run 50366315121): SWP_NOSIZE | SWP_NOMOVE and SWP_SHOWWINDOW or
/// SWP_HIDEWINDOW. A child's also SWP_NOZORDER | SWP_NOACTIVATE (0x57,
/// 0x97). A top-level window's being shown and activated (`active`)
/// neither (0x43), shown without (SW_SHOWNA) SWP_NOACTIVATE (0x53);
/// being hidden neither when it is the active window (0x83), else both
/// (0x97). WM_WINDOWPOSCHANGED's are these with SWP_NOZORDER (unless
/// the activation changed its place among the windows) and 0x1800.
pub fn show_flags(child: bool, show: bool, active: bool) -> u32 {
    let quiet = match (child, show, active) {
        (true, _, _) | (false, false, false) => 0x14,
        (false, true, false) => 0x10,
        (false, _, true) => 0,
    };
    0x3 | if show { 0x40 } else { 0x80 } | quiet
}

/// Whether a window gets its first WM_SIZE and WM_MOVE as it is made (a
/// WS_CHILD or WS_POPUP one) and not when ShowWindow first shows it (an
/// overlapped one). #860: run 50366315121.
pub fn sized_when_made(style: u32) -> bool {
    style & (WS_CHILD | WS_POPUP) != 0
}

// ── The least and the most a window is sized to (#925) ──────────────────
//
// Windows Server 2022 and 2025, windows-oracle run 50481905052 of
// scripts/windows-oracle/track925.c, kept as
// testdata/track925-windows.txt. A window with a sizing frame
// (WS_THICKFRAME) and one that is neither WS_POPUP nor WS_CHILD has its
// size held, whoever sizes it:
//
// * CreateWindowEx sends it WM_GETMINMAXINFO (after HCBT_CREATEWND,
//   before WM_NCCREATE, which still says the size asked for) and makes it
//   no larger than the ptMaxTrackSize and no smaller than the
//   ptMinTrackSize the window left there, nor than its two frames;
// * DefWindowProc's WM_WINDOWPOSCHANGING, for a placement with a size
//   (no SWP_NOSIZE), sends WM_GETMINMAXINFO and writes the held size into
//   the WINDOWPOS: no larger than ptMaxTrackSize, no smaller than
//   ptMinTrackSize nor than the least a window of its kind is
//   (`least_size`), the smallest winning. A window that answers
//   WM_WINDOWPOSCHANGING itself, and SWP_NOSENDCHANGING, get the size
//   asked for.
//
// A WS_POPUP or WS_CHILD window without a sizing frame, captioned or not,
// is sent no WM_GETMINMAXINFO and takes any size. The numbers are
// Windows' with its frame of 8 (7 without a caption), which OTW's frame
// is too since #896 (`frame_width`): 120 wide under a caption.

/// Whether a window of this style has its size held (above).
pub fn tracks_size(style: u32) -> bool {
    style & WS_THICKFRAME != 0 || style & (WS_POPUP | WS_CHILD) == 0
}

/// SM_CXMINTRACK and SM_CYMINTRACK (and SM_CXMIN, SM_CYMIN) where a
/// sizing frame is `system_frame` wide: a caption over a client area 120
/// wide and nothing high. 136 x 39 on Windows, whose frame is 8.
pub fn min_track_metric(system_frame: i32) -> (i32, i32) {
    (120 + 2 * system_frame, CAPTION_HEIGHT + 2 * system_frame)
}

/// SM_CXMAXTRACK and SM_CYMAXTRACK: the screen, two frames and 4 (1044 x
/// 788 on Windows' screen of 1024 x 768).
pub fn max_track_metric(screen: (i32, i32), system_frame: i32) -> (i32, i32) {
    (screen.0 + 2 * system_frame + 4, screen.1 + 2 * system_frame + 4)
}

/// Whether Windows counts the window as captioned for its least size:
/// either bit of WS_CAPTION (a WS_POPUP | WS_THICKFRAME | WS_BORDER one
/// is held to 136 x 39 like a WS_OVERLAPPEDWINDOW one), and any window
/// that is neither WS_POPUP nor WS_CHILD, which Windows gives a caption.
fn track_captioned(style: u32) -> bool {
    style & WS_CAPTION != 0 || style & (WS_POPUP | WS_CHILD) == 0
}

/// The ptMinTrackSize WM_GETMINMAXINFO is given: the system's for a
/// captioned window, a tool window's and an uncaptioned one's two frames
/// (16 x 16 and 14 x 14 on Windows), 2 x 2 without a frame (#896: a
/// WS_POPUP window maximized). `frame` is the window's own.
pub fn given_min_track(style: u32, ex_style: u32, system_frame: i32, frame: i32) -> (i32, i32) {
    if track_captioned(style) && ex_style & WS_EX_TOOLWINDOW == 0 {
        min_track_metric(system_frame)
    } else {
        (2 * frame.max(1), 2 * frame.max(1))
    }
}

/// The least DefWindowProc's WM_WINDOWPOSCHANGING leaves a window,
/// whatever smaller ptMinTrackSize it answered: the system's minimum
/// under a caption; a tool window's caption with its small close button
/// when it has a system menu (42 x 39 on Windows, 20 x 39 without);
/// two frames without a caption (14 x 14).
pub fn least_size(style: u32, ex_style: u32, system_frame: i32, frame: i32) -> (i32, i32) {
    if !track_captioned(style) {
        (2 * frame, 2 * frame)
    } else if ex_style & WS_EX_TOOLWINDOW != 0 {
        let button = if style & WS_SYSMENU != 0 { SMALL_CAPTION_BUTTON.0 } else { 0 };
        (2 * system_frame + 4 + button, CAPTION_HEIGHT + 2 * system_frame)
    } else {
        min_track_metric(system_frame)
    }
}

/// A size held between the window's track sizes: no more than `max`, no
/// less than `min` nor `least` (the smallest wins over the largest: a
/// window that says 500 x 400 at least and 150 x 120 at most is 500 x
/// 400).
pub fn held_size(size: (i32, i32), min: (i32, i32), max: (i32, i32), least: (i32, i32)) -> (i32, i32) {
    (size.0.min(max.0).max(min.0.max(least.0)), size.1.min(max.1).max(min.1.max(least.1)))
}

/// WM_GETMINMAXINFO sent to a window whose size is held: the
/// ptMinTrackSize and ptMaxTrackSize it leaves in the MINMAXINFO, which
/// it is given filled in (the size and place it would be maximized to:
/// the screen, or its parent's client area, and its two frames; the
/// track sizes of `given_min_track` and SM_CXMAXTRACK). None: a window
/// that is not held (it is sent nothing).
pub fn ask_min_max(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> Option<((i32, i32), (i32, i32))> {
    let style = ctx.shared.borrow().gui.window(hwnd)?.style;
    if !tracks_size(style) {
        return None;
    }
    let info = min_max_info(ctx, memory, hwnd)?;
    Some((info.min_track, info.max_track))
}

/// What a window left in the MINMAXINFO of a WM_GETMINMAXINFO.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MinMaxInfo {
    pub max_size: (i32, i32),
    pub max_position: (i32, i32),
    pub min_track: (i32, i32),
    pub max_track: (i32, i32),
}

/// WM_GETMINMAXINFO sent to any window, held or not (maximizing asks
/// every window, a WS_POPUP one too: #954, run 50496517569), filled in
/// as `ask_min_max` says. None: no such window.
pub fn min_max_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> Option<MinMaxInfo> {
    let (style, ex_style, area, screen) = {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(hwnd)?;
        let area = if window.style & WS_CHILD != 0 { shared.gui.window(window.parent).map_or(shared.gui.screen, client_size) } else { shared.gui.screen };
        (window.style, window.ex_style, area, shared.gui.screen)
    };
    let frame = frame_width(style, ex_style);
    let min = given_min_track(style, ex_style, SYSTEM_FRAME, frame);
    let max = max_track_metric(screen, SYSTEM_FRAME);
    // MINMAXINFO: ptReserved, ptMaxSize, ptMaxPosition, ptMinTrackSize,
    // ptMaxTrackSize; the same in both layouts.
    let given = [0, 0, area.0 + 2 * frame, area.1 + 2 * frame, -frame, -frame, min.0, min.1, max.0, max.1];
    let info = scratch(ctx, 40);
    let left: Vec<i32> = if info == 0 {
        given.to_vec()
    } else {
        let _ = memory.write_bytes(info, &given.iter().flat_map(|v: &i32| v.to_le_bytes()).collect::<Vec<u8>>());
        send(ctx, memory, hwnd, WM_GETMINMAXINFO, 0, info);
        let left = memory.read_bytes(info, 40).map_or(given.to_vec(), |bytes| bytes.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect());
        free_scratch(ctx, info);
        left
    };
    Some(MinMaxInfo { max_size: (left[2], left[3]), max_position: (left[4], left[5]), min_track: (left[6], left[7]), max_track: (left[8], left[9]) })
}

/// The track sizes a sizing loop holds the window between (#954: the
/// sizing drag and the keyboard's Size ask WM_GETMINMAXINFO once, after
/// WM_SYSCOMMAND, and hold the dragged edge so the window stays between
/// ptMinTrackSize and ptMaxTrackSize; never smaller than DefWindowProc
/// leaves a window, #925).
fn sizing_track(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> ((i32, i32), (i32, i32)) {
    let least = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), least_size_of);
    match ask_min_max(ctx, memory, hwnd) {
        Some((min, max)) => ((min.0.max(least.0), min.1.max(least.1)), max),
        None => (least, (i32::MAX / 4, i32::MAX / 4)),
    }
}

/// SetCapture: the mouse goes to `hwnd` (none: ReleaseCapture), and the
/// window that had it is told, WM_CAPTURECHANGED with the new holder in
/// lParam, once the capture has moved: also a window that takes it again
/// (lParam itself). Windows Server 2022 and 2025, #940
/// (scripts/windows-oracle/user940.c, run 50496517569,
/// testdata/user940-windows.txt). The window that had it.
pub fn set_capture(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let previous = core::mem::replace(&mut ctx.shared.borrow_mut().gui.capture, hwnd);
    if previous != 0 && is_window(ctx, previous) {
        send(ctx, memory, previous, WM_CAPTURECHANGED, 0, hwnd);
    }
    previous
}

/// The least a window can be dragged to, without asking it: what
/// `least_size` says of its styles.
pub fn least_size_of(window: &GuestWindow) -> (i32, i32) {
    least_size(window.style, window.ex_style, SYSTEM_FRAME, frame_width(window.style, window.ex_style))
}

pub fn set_window_pos(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    after: u32,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: u32,
) -> bool {
    let frame = ctx.shared.borrow().gui.window(hwnd).map(nc_insets);
    set_window_pos_framed(ctx, memory, hwnd, after, (x, y, cx, cy), flags, frame)
}

/// SetWindowPos of a window whose frame was `frame_before` (`nc_insets`)
/// before what the caller just changed of it: SetMenu, which gives the
/// window its menu and then places it, says a client area that moved
/// (#924).
pub fn set_window_pos_framed(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    after: u32,
    (x, y, cx, cy): (i32, i32, i32, i32),
    flags: u32,
    insets_before: Option<(i32, i32, i32, i32)>,
) -> bool {
    const SWP_NOSIZE: u32 = 0x1;
    const SWP_NOMOVE: u32 = 0x2;
    const SWP_NOZORDER: u32 = 0x4;
    const SWP_NOREDRAW: u32 = 0x8;
    const SWP_NOACTIVATE: u32 = 0x10;
    const SWP_FRAMECHANGED: u32 = 0x20;
    const SWP_SHOWWINDOW: u32 = 0x40;
    const SWP_HIDEWINDOW: u32 = 0x80;
    let visible_chain_before = is_visible_chain(&ctx.shared.borrow().gui, hwnd);
    // (SWP_FRAMECHANGED alone: the client area is repainted only if the
    // new frame moved or resized it, below.)
    let mut frame_only = false;
    let info = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map(|w| {
            (
                Rect::sized(w.x, w.y, w.width, w.height),
                w.style,
                w.parent,
                w.visible,
            )
        })
    };
    let Some((old, style, parent, visible)) = info else {
        return false;
    };
    let child = style & WS_CHILD != 0;
    // WM_WINDOWPOSCHANGING lets the window adjust the new placement: it
    // always comes, and says what the caller gave, the x, y and size
    // as they were passed (zeros with SWP_NOMOVE and SWP_NOSIZE) and
    // the caller's flags (#844: Windows Server 2022 and 2025, run
    // 50324295889). What the window leaves there is what happens: its
    // x and y unless SWP_NOMOVE is (still) set, its size unless
    // SWP_NOSIZE is. WINDOWPOS in the process's layout.
    let wp = scratch(ctx, 48);
    let wp_view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
    let write_wp = |memory: &mut dyn GuestMemory, rect: (i32, i32, i32, i32), flags: u32| {
        for (index, value) in [hwnd, after, rect.0 as u32, rect.1 as u32, rect.2 as u32, rect.3 as u32, flags].iter().enumerate() {
            wp_view.set(memory, index, *value);
        }
    };
    write_wp(memory, (x, y, cx, cy), flags);
    send(ctx, memory, hwnd, WM_WINDOWPOSCHANGING, 0, wp);
    let v = |memory: &mut dyn GuestMemory, index: usize| wp_view.get32(memory, index) as i32;
    let (x, y, cx, cy) = (v(memory, 2), v(memory, 3), v(memory, 4), v(memory, 5));
    let placed = wp_view.get32(memory, 6) & (SWP_NOMOVE | SWP_NOSIZE);
    let flags = flags & !(SWP_NOMOVE | SWP_NOSIZE) | placed;
    let mut new = old;
    if flags & SWP_NOMOVE == 0 {
        new = Rect::sized(x, y, new.width(), new.height());
    }
    if flags & SWP_NOSIZE == 0 {
        let combo = ctx.shared.borrow().gui.window(hwnd).is_some_and(crate::win32::controls::is_combo_window);
        let cy = match closed_combo_height(ctx, hwnd, combo, style) {
            Some(closed) => {
                // (The height asked for past the field: its list's room,
                // #861.)
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.drop_height = cy.saturating_sub(closed).max(0);
                }
                closed
            }
            None => cy,
        };
        new = Rect::sized(new.left, new.top, cx.clamp(0, WINDOW_SIZE_LARGEST), cy.clamp(0, WINDOW_SIZE_LARGEST));
    }
    // (A window maximized over the whole screen fills the work area,
    // whatever its WM_WINDOWPOSCHANGING left, #954.)
    if ctx.shared.borrow().gui.fit_maximized == hwnd {
        ctx.shared.borrow_mut().gui.fit_maximized = 0;
        let (sw, sh) = ctx.shared.borrow().gui.screen;
        // (Windows: one placed at or above the screen's corner and at
        // least as large, -30,-40 1044 x 788 too; not 10,20 1040 x 784
        // nor -8,-8 300 x 200.)
        if new.left <= 0 && new.top <= 0 && new.width() >= sw && new.height() >= sh {
            let frame = frame_width(style, 0);
            new = Rect::sized(-frame, -frame, sw + 2 * frame, sh - TASKBAR_HEIGHT + 2 * frame);
        }
    }
    let moved = new.left != old.left || new.top != old.top;
    let sized = new.width() != old.width() || new.height() != old.height();
    if std::env::var_os("OTW_DEBUG_POS").is_some() {
        eprintln!("[pos] {hwnd:#x} {old:?} -> {new:?} flags={flags:#x}");
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(window) = shared.gui.window_mut(hwnd) {
            window.x = new.left;
            window.y = new.top;
            window.width = new.width();
            window.height = new.height();
            if sized || flags & SWP_FRAMECHANGED != 0 {
                window.nc_dirty = true;
            }
        }
        // (Its menu bar wraps into the rows its new width leaves it, #897.)
        if !child && (sized || flags & SWP_FRAMECHANGED != 0) {
            crate::win32::menu::sync_bar_rows(&mut shared, hwnd);
        }
        if flags & SWP_NOZORDER == 0 {
            if let Some(index) = shared.gui.windows.iter().position(|w| w.hwnd == hwnd) {
                let window = shared.gui.windows.remove(index);
                let position = match after {
                    1 => {
                        // HWND_BOTTOM: before the first sibling.
                        shared
                            .gui
                            .windows
                            .iter()
                            .position(|w| {
                                (w.parent == parent && child && w.style & WS_CHILD != 0)
                                    || (!child && w.style & WS_CHILD == 0)
                            })
                            .unwrap_or(0)
                    }
                    0 | 0xFFFF_FFFF | 0xFFFF_FFFE => shared.gui.windows.len(),
                    other => shared
                        .gui
                        .windows
                        .iter()
                        .position(|w| w.hwnd == other)
                        .unwrap_or(shared.gui.windows.len()),
                };
                let position = position.min(shared.gui.windows.len());
                shared.gui.windows.insert(position, window);
                if after == 0xFFFF_FFFF {
                    if let Some(window) = shared.gui.window_mut(hwnd) {
                        window.ex_style |= WS_EX_TOPMOST;
                    }
                } else if after == 0xFFFF_FFFE {
                    if let Some(window) = shared.gui.window_mut(hwnd) {
                        window.ex_style &= !WS_EX_TOPMOST;
                    }
                }
            }
        }
        if !child {
            ensure_surface(&mut shared, hwnd);
        }
        if flags & SWP_NOREDRAW == 0
            && (sized || moved || flags & (SWP_FRAMECHANGED | SWP_NOZORDER) != SWP_NOZORDER)
        {
            if child && visible && (sized || moved) {
                invalidate_parent_area(&mut shared.gui, parent, old);
                invalidate_all(&mut shared.gui, hwnd);
            } else if !child && sized {
                invalidate_all(&mut shared.gui, hwnd);
            } else if flags & SWP_FRAMECHANGED != 0 {
                frame_only = true;
            } else if child && visible && flags & SWP_NOZORDER == 0 {
                invalidate_all(&mut shared.gui, hwnd);
            }
        } else if sized && !child {
            invalidate_all(&mut shared.gui, hwnd);
        }
        shared.gui.mark_dirty();
    }
    // (Shown or hidden here: the one WM_WINDOWPOSCHANGED below says it.)
    let mut shown = false;
    if flags & SWP_SHOWWINDOW != 0 && !visible {
        show_window_quietly(ctx, memory, hwnd, if flags & SWP_NOACTIVATE != 0 { 8 } else { 5 });
        shown = true;
    } else if flags & SWP_HIDEWINDOW != 0 && visible {
        show_window_quietly(ctx, memory, hwnd, 0);
        shown = true;
    }
    // (WM_WINDOWPOSCHANGED's x is in device units: a mirrored parent's
    // child's is not the x it was given, which WM_WINDOWPOSCHANGING still
    // says, #822.)
    let device = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map_or(new, |w| Rect::sized(rtl::device_left(&shared.gui, w), new.top, new.width(), new.height()))
    };
    // (A window nobody sees, itself hidden or inside a hidden window, and
    // not shown by this: SWP_NOREDRAW is added, 0x001c for a MoveWindow.
    // #882, run 50393678413.)
    let unseen = !shown && !visible_chain_before && !is_visible_chain(&ctx.shared.borrow().gui, hwnd);
    // (A menu bar that wraps into more or fewer rows moves the client
    // area and changes its size, in a window that did neither: 0x0037
    // for DrawMenuBar's SWP_FRAMECHANGED, 0x0006 for a window made wider.
    // #897, run 50468784227.)
    let insets = ctx.shared.borrow().gui.window(hwnd).map(nc_insets);
    let mut told = changed_flags(flags | if unseen { SWP_NOREDRAW } else { 0 }, moved, sized);
    if let (Some(before), Some(now)) = (insets_before, insets) {
        if before != now {
            told &= !0x800;
        }
        if (before.0, before.1) != (now.0, now.1) {
            told &= !0x1000;
        }
    }
    write_wp(memory, (device.left, device.top, device.width(), device.height()), told);
    if sized || flags & SWP_FRAMECHANGED != 0 {
        calc_nc_size(ctx, memory, hwnd);
    }
    // A frame that changed and left the client area where and as large as
    // it was: the frame is drawn again, the client area keeps its pixels
    // and gets no WM_PAINT (SetWindowTheme's frame change on Windows:
    // theme1080b, #1080).
    {
        let mut shared = ctx.shared.borrow_mut();
        let (now, placed) = shared.gui.window(hwnd).map_or((None, None), |w| (Some(nc_insets(w)), w.frame_placed));
        if frame_only && (placed.is_none() || now != placed) {
            invalidate_all(&mut shared.gui, hwnd);
        }
        if let (Some(window), Some(now)) = (shared.gui.window_mut(hwnd), now) {
            window.frame_placed = Some(now);
        }
        shared.gui.mark_dirty();
    }
    if moved || sized || shown || flags & SWP_FRAMECHANGED != 0 {
        send(ctx, memory, hwnd, WM_WINDOWPOSCHANGED, 0, wp);
    }
    free_scratch(ctx, wp);
    if flags & SWP_NOACTIVATE == 0 && !child && flags & SWP_NOZORDER == 0 && is_window(ctx, hwnd) {
        let visible = ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.visible)
            .unwrap_or(false);
        if visible {
            activate_told(ctx, memory, hwnd, 1, PosTold::Changing);
        }
    }
    true
}

// ── DefWindowProc ────────────────────────────────────────────────────────

pub fn def_window_proc(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> u32 {
    if let Some(result) = crate::win32::kbdapi::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam) {
        return result;
    }
    // WM_SETICON and WM_GETICON: the window's own icons (#870).
    if let Some(result) = crate::win32::icon::def_window_proc(ctx, hwnd, msg, wparam, lparam) {
        return result;
    }
    match msg {
        // WM_NOTIFYFORMAT: as the window takes its text (Wine's
        // DefWindowProc): a tooltip asks its tools' windows (#729).
        0x0055 => {
            if crate::win32::misc::is_window_unicode(ctx, hwnd) { 2 } else { 1 }
        }
        WM_NCCREATE => {
            if lparam != 0 {
                let title_va = crate::win32::x64::View::new(memory, &crate::win32::x64::CREATESTRUCT, lparam).get32(memory, 9);
                if title_va >= 0x10000 {
                    // (CreateWindowExW's title whole, #677.)
                    let title = read_cstr(memory, title_va);
                    let units = crate::win32::unicode::text_units(ctx, &title);
                    let mut shared = ctx.shared.borrow_mut();
                    if let Some(window) = shared.gui.window_mut(hwnd) {
                        window.title = String::from_utf16_lossy(&units);
                        if window.style & WS_CHILD == 0 {
                            crate::win32::kobj::with(|k| k.set_top_level_title(hwnd, &window.title));
                        }
                    }
                }
            }
            1
        }
        WM_NCCALCSIZE => {
            // The standard frame: the proposed window rectangle less the
            // borders, caption and menu bar (wParam FALSE: lParam is that
            // rectangle; TRUE: an NCCALCSIZE_PARAMS that starts with it).
            if lparam != 0 {
                // Fitted to the proposed rectangle's size, its right and
                // bottom not before its left and top (#1018).
                let window = ctx.shared.borrow().gui.window(hwnd).cloned();
                if let (Some(window), Some(rect)) = (window, memory.read_bytes(lparam, 16)) {
                    let v: Vec<i32> = rect.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                    let (l, t, r, b) = window_fit(&GuestWindow { width: v[2] - v[0], height: v[3] - v[1], ..window }).insets;
                    let (left, top) = (v[0] + l, v[1] + t);
                    let mut out = Vec::new();
                    for value in [left, top, (v[2] - r).max(left), (v[3] - b).max(top)] {
                        out.extend_from_slice(&value.to_le_bytes());
                    }
                    let _ = memory.write_bytes(lparam, &out);
                }
            }
            0
        }
        WM_NCHITTEST => {
            let shared = ctx.shared.borrow();
            let Some(window) = shared.gui.window(hwnd) else {
                return HTNOWHERE as u32;
            };
            let (wx, wy) = window_screen_origin(&shared.gui, hwnd);
            nc_hit_test(window, lo(lparam) - wx, hi(lparam) - wy) as u32
        }
        WM_NCPAINT => {
            paint_nc(&mut ctx.shared.borrow_mut(), hwnd);
            0
        }
        WM_NCACTIVATE => {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.nc_dirty = true;
            }
            let mut shared = ctx.shared.borrow_mut();
            if shared.gui.window(hwnd).is_some() {
                shared.gui.window_mut(hwnd).unwrap().nc_dirty = false;
                paint_nc(&mut shared, hwnd);
            }
            1
        }
        WM_ERASEBKGND => {
            let background = {
                let shared = ctx.shared.borrow();
                let class = shared
                    .gui
                    .window(hwnd)
                    .map(|w| w.class.clone())
                    .unwrap_or_default();
                shared
                    .gui
                    .classes
                    .iter()
                    .find(|c| c.name.eq_ignore_ascii_case(&class))
                    .map(|c| c.background)
                    .unwrap_or(0)
            };
            if background == 0 {
                return 0;
            }
            let brush = if background <= 31 {
                SYSBRUSH_BASE + (background - 1) * 4
            } else {
                background
            };
            fill_client(ctx, memory, wparam, hwnd, brush);
            1
        }
        WM_PAINT => {
            let ps = scratch(ctx, 80);
            let hdc = begin_paint(ctx, memory, hwnd, ps);
            end_paint(ctx, hwnd, hdc);
            free_scratch(ctx, ps);
            0
        }
        WM_CLOSE => {
            destroy_window(ctx, memory, hwnd);
            0
        }
        WM_SETTEXT => {
            // (A W caller's text whole, #677.)
            let text = read_cstr(memory, lparam);
            let title = String::from_utf16_lossy(&crate::win32::unicode::text_units(ctx, &text));
            if std::env::var_os("OTW_TRACE_TITLES").is_some() {
                eprintln!("[title] {hwnd:#x} {title}");
            }
            let mut shared = ctx.shared.borrow_mut();
            if let Some(window) = shared.gui.window_mut(hwnd) {
                window.title = title;
                window.nc_dirty = true;
                if window.style & WS_CHILD == 0 {
                    crate::win32::kobj::with(|k| k.set_top_level_title(hwnd, &window.title));
                }
            }
            shared.gui.mark_dirty();
            1
        }
        WM_GETTEXT => {
            let units = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| crate::win32::unicode::title_units(&w.title))
                .unwrap_or_default();
            if wparam == 0 {
                return 0;
            }
            let mut units = units;
            units.truncate(wparam as usize - 1);
            // (Best fit for what the code page lacks, #707.)
            let title = crate::win32::unicode::fit_per_unit(&units);
            let _ = write_cstr(memory, lparam, &title);
            // (The UTF-16 title for a W caller, #677.)
            crate::win32::unicode::wide_reply(ctx, &title, &units);
            title.len() as u32
        }
        WM_GETTEXTLENGTH => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| crate::win32::unicode::string_to_ansi(&w.title).len() as u32)
            .unwrap_or(0),
        WM_SETFONT => {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.font = wparam;
            }
            0
        }
        WM_GETFONT => ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.font)
            .unwrap_or(0),
        WM_MOUSEACTIVATE => {
            let parent = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .filter(|w| w.style & WS_CHILD != 0)
                .map(|w| w.parent)
                .unwrap_or(0);
            if parent != 0 {
                let result = send(ctx, memory, parent, WM_MOUSEACTIVATE, wparam, lparam);
                if result != 0 {
                    return result;
                }
            }
            1 // MA_ACTIVATE
        }
        WM_SETCURSOR => {
            let parent = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .filter(|w| w.style & WS_CHILD != 0)
                .map(|w| w.parent)
                .unwrap_or(0);
            if parent != 0 && send(ctx, memory, parent, WM_SETCURSOR, wparam, lparam) != 0 {
                return 1;
            }
            let set = default_set_cursor(&mut ctx.shared.borrow_mut().gui, hwnd, lo(lparam));
            // A class cursor the program made or loaded shows its image
            // (#709).
            let handle = ctx.shared.borrow().gui.shown.cursor_handle();
            if let Some(image) = cursor_image(ctx, handle) {
                ctx.shared.borrow().gui.shown.set_cursor_image(handle, Some(image));
            }
            set as u32
        }
        WM_ACTIVATE => {
            if lo(wparam) != 0 && hi(wparam) == 0 {
                let focus = ctx.shared.borrow().gui.focus_hwnd;
                let inside = focus == hwnd || is_descendant(&ctx.shared.borrow().gui, focus, hwnd);
                if !inside {
                    set_focus(ctx, memory, hwnd);
                }
            }
            0
        }
        // WM_CANCELMODE: the window lets the mouse go (#940).
        WM_CANCELMODE => {
            release_held_capture(ctx, memory, hwnd);
            0
        }
        // The size asked for, held between the window's track sizes
        // (#925, above).
        WM_WINDOWPOSCHANGING => {
            if lparam != 0 {
                let view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, lparam);
                if view.get32(memory, 6) & 0x1 == 0 {
                    let least = ctx.shared.borrow().gui.window(hwnd).map(least_size_of);
                    if let (Some(least), Some((min, max))) = (least, ask_min_max(ctx, memory, hwnd)) {
                        let asked = (view.get32(memory, 4) as i32, view.get32(memory, 5) as i32);
                        let held = held_size(asked, min, max, least);
                        view.set(memory, 4, held.0 as u32);
                        view.set(memory, 5, held.1 as u32);
                    }
                }
            }
            0
        }
        WM_WINDOWPOSCHANGED => {
            if lparam != 0 {
                let flags = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, lparam).get32(memory, 6);
                let (cw, ch, x, y, width_moves) = {
                    let shared = ctx.shared.borrow();
                    match shared.gui.window(hwnd) {
                        Some(w) => {
                            let (cw, ch) = client_size(w);
                            let (l, t, _, _) = nc_insets(w);
                            // (A mirrored parent's child: in device
                            // units, and moved by a change of its width
                            // too, as on Windows: #822.)
                            (cw, ch, rtl::device_left(&shared.gui, w) + l, w.y + t, rtl::in_mirrored_parent(&shared.gui, w))
                        }
                        None => return 0,
                    }
                };
                if flags & 0x2 == 0 || (width_moves && flags & 0x1 == 0) {
                    send(ctx, memory, hwnd, WM_MOVE, 0, make_long(x, y));
                }
                if flags & 0x1 == 0 || flags & 0x20 != 0 {
                    let (maximized, minimized) = ctx
                        .shared
                        .borrow()
                        .gui
                        .window(hwnd)
                        .map(|w| (w.maximized, w.minimized))
                        .unwrap_or((false, false));
                    let kind = if minimized {
                        1
                    } else if maximized {
                        2
                    } else {
                        0
                    };
                    // A minimized window has no client area (SIZE_MINIMIZED, 0 x 0).
                    let size = if minimized { 0 } else { make_long(cw, ch) };
                    // (No WM_SIZE for a frame changed around a client area
                    // as large as it was and in the state it was told
                    // last, SWP_NOSIZE | SWP_NOCLIENTSIZE: SetWindowTheme's
                    // on Windows, theme1080b, #1080. A minimize or restore
                    // that changes no size still says its new state.)
                    let unchanged = flags & 0x801 == 0x801
                        && ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.size_told == Some((kind, size)));
                    if !unchanged {
                        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                            w.size_told = Some((kind, size));
                        }
                        send(ctx, memory, hwnd, WM_SIZE, kind, size);
                    }
                }
            }
            0
        }
        WM_GETMINMAXINFO => 0,
        // A WH_CBT hook may refuse it (HCBT_SYSCOMMAND, #793).
        WM_SYSCOMMAND if cbt_refuses(ctx, memory, HCBT_SYSCOMMAND, wparam, lparam) => 0,
        WM_SYSCOMMAND => {
            match wparam & 0xFFF0 {
                0xF060 => {
                    // SC_CLOSE
                    send(ctx, memory, hwnd, WM_CLOSE, 0, 0);
                }
                0xF020 => {
                    show_window(ctx, memory, hwnd, 6);
                }
                0xF030 => {
                    show_window(ctx, memory, hwnd, 3);
                }
                0xF120 => {
                    show_window(ctx, memory, hwnd, 9);
                }
                0xF100 if lparam == 0x20 => {
                    // SC_KEYMENU with a space (Alt+Space): the window menu.
                    crate::win32::menu::track_system_menu(ctx, memory, hwnd, None);
                }
                0xF100 => {
                    // SC_KEYMENU: Alt+letter or F10 opens the menu bar.
                    crate::win32::menu::key_menu(ctx, memory, hwnd, lparam);
                }
                0xF090 => {
                    // SC_MOUSEMENU: the window menu from the caption icon.
                    crate::win32::menu::track_system_menu(ctx, memory, hwnd, None);
                }
                // SC_MOVE and SC_SIZE: from the keyboard; with the frame
                // part pressed in the low bits (HTCAPTION, WMSZ_LEFT to
                // WMSZ_BOTTOMRIGHT), the press's loop at lParam's point,
                // as WM_NCLBUTTONDOWN starts it (#994).
                0xF010 if wparam & 0xF != 0 => move_size_loop(ctx, memory, hwnd, HTCAPTION, lo(lparam), hi(lparam)),
                0xF000 if wparam & 0xF != 0 => move_size_loop(ctx, memory, hwnd, HTLEFT + (wparam & 0xF) as i32 - 1, lo(lparam), hi(lparam)),
                0xF010 => keyboard_move_size(ctx, memory, hwnd, false),
                0xF000 => keyboard_move_size(ctx, memory, hwnd, true),
                _ => {}
            }
            0
        }
        WM_NCLBUTTONDOWN => {
            match wparam as i32 {
                HTMENU => {
                    crate::win32::menu::track_menu_bar(ctx, memory, hwnd, lo(lparam), hi(lparam))
                }
                HTCLOSE => {
                    if track_caption_button(ctx, memory, hwnd, HTCLOSE) {
                        send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF060, lparam);
                    }
                }
                HTMAXBUTTON => {
                    if track_caption_button(ctx, memory, hwnd, HTMAXBUTTON) {
                        let maximized = ctx
                            .shared
                            .borrow()
                            .gui
                            .window(hwnd)
                            .map(|w| w.maximized)
                            .unwrap_or(false);
                        send(
                            ctx,
                            memory,
                            hwnd,
                            WM_SYSCOMMAND,
                            if maximized { 0xF120 } else { 0xF030 },
                            lparam,
                        );
                    }
                }
                HTMINBUTTON => {
                    if track_caption_button(ctx, memory, hwnd, HTMINBUTTON) {
                        send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF020, lparam);
                    }
                }
                HTSYSMENU => {
                    send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF090, lparam);
                }
                // The caption or the frame: WM_SYSCOMMAND SC_MOVE |
                // HTCAPTION or SC_SIZE | the WMSZ edge, whose
                // DefWindowProc runs the loop (#994: Windows' order, and a
                // window that eats SC_MOVE stays where it is).
                HTCAPTION => {
                    send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF010 | HTCAPTION as u32, lparam);
                }
                HTLEFT..=HTBOTTOMRIGHT => {
                    send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF000 | sizing_edge(wparam as i32), lparam);
                }
                HTHSCROLL | HTVSCROLL => scroll_track(
                    ctx,
                    memory,
                    hwnd,
                    wparam as i32 == HTVSCROLL,
                    lo(lparam),
                    hi(lparam),
                ),
                _ => {}
            }
            0
        }
        WM_NCLBUTTONDBLCLK => {
            if wparam as i32 == HTSYSMENU {
                send(ctx, memory, hwnd, WM_SYSCOMMAND, 0xF060, lparam);
            }
            if wparam as i32 == HTCAPTION {
                let (style, maximized) = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(hwnd)
                    .map(|w| (w.style, w.maximized))
                    .unwrap_or((0, false));
                if style & WS_MAXIMIZEBOX != 0 {
                    send(
                        ctx,
                        memory,
                        hwnd,
                        WM_SYSCOMMAND,
                        if maximized { 0xF120 } else { 0xF030 },
                        lparam,
                    );
                }
            }
            0
        }
        WM_SYSKEYDOWN => {
            // Alt or F10 alone arms the menu bar; any other key disarms it.
            ctx.shared.borrow_mut().gui.alt_alone = (wparam == 0x12 || wparam == 0x79)
                && lparam & 0x4000_0000 == 0
                || (wparam == 0x12 && ctx.shared.borrow().gui.alt_alone);
            if wparam == 0x73 && lparam & (1 << 29) != 0 {
                // Alt+F4: SC_CLOSE posted to the top-level window, as
                // Windows does, whichever of its windows has the focus.
                // (Sent to a focused child, DefWindowProc's WM_CLOSE would
                // destroy that child under the program: Notepad++ went on
                // using its destroyed editor and faulted, #55.)
                let top = {
                    let shared = ctx.shared.borrow();
                    let top = shared.gui.top_level_for(hwnd).unwrap_or(hwnd);
                    let class = shared.gui.window(top).map(|w| w.class.clone()).unwrap_or_default();
                    let no_close = find_class(&shared.gui, &class).is_some_and(|c| c.style & CS_NOCLOSE != 0);
                    (!no_close).then_some(top)
                };
                if let Some(top) = top {
                    post(ctx, top, WM_SYSCOMMAND, SC_CLOSE, 0);
                }
            }
            0
        }
        WM_SYSKEYUP => {
            let armed = std::mem::take(&mut ctx.shared.borrow_mut().gui.alt_alone);
            if armed && (wparam == 0x12 || wparam == 0x79) {
                let top = ctx.shared.borrow().gui.top_level_for(hwnd).unwrap_or(hwnd);
                send(ctx, memory, top, WM_SYSCOMMAND, 0xF100, 0);
            }
            0
        }
        WM_SYSCHAR => {
            let top = ctx.shared.borrow().gui.top_level_for(hwnd).unwrap_or(hwnd);
            if wparam != 0x0D {
                send(ctx, memory, top, WM_SYSCOMMAND, 0xF100, wparam);
            }
            0
        }
        WM_CTLCOLORMSGBOX..=WM_CTLCOLORSTATIC => {
            let hdc = wparam;
            let (text, back, brush) = match msg {
                WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => (8, 5, SYSBRUSH_BASE + 5 * 4),
                WM_CTLCOLORSCROLLBAR => (8, 15, SYSBRUSH_BASE + 15 * 4),
                _ => (18, 15, SYSBRUSH_BASE + 15 * 4),
            };
            let mut shared = ctx.shared.borrow_mut();
            if let Some(dc) = shared.gdi.dcs.get_mut(&hdc) {
                dc.attrs.text_color = gfx::rgb_to_colorref(sys_color(text));
                dc.attrs.bk_color = gfx::rgb_to_colorref(sys_color(back));
            }
            brush
        }
        WM_NCRBUTTONUP => {
            send(ctx, memory, hwnd, WM_CONTEXTMENU, hwnd, lparam);
            0
        }
        WM_CONTEXTMENU if is_caption_point(ctx, hwnd, lo(lparam), hi(lparam)) => {
            crate::win32::menu::track_system_menu(
                ctx,
                memory,
                hwnd,
                Some((lo(lparam), hi(lparam))),
            );
            0
        }
        WM_CONTEXTMENU | WM_PARENTNOTIFY => {
            if msg == WM_CONTEXTMENU {
                let parent = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(hwnd)
                    .filter(|w| w.style & WS_CHILD != 0)
                    .map(|w| w.parent)
                    .unwrap_or(0);
                if parent != 0 {
                    send(ctx, memory, parent, msg, wparam, lparam);
                }
            }
            0
        }
        // The wheel, unused by a child: its parent's.
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let parent = {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).filter(|w| w.style & WS_CHILD != 0).map(|w| w.parent).unwrap_or(0)
            };
            if parent != 0 {
                send(ctx, memory, parent, msg, wparam, lparam)
            } else {
                0
            }
        }
        WM_RBUTTONUP => {
            let (sx, sy) = {
                let shared = ctx.shared.borrow();
                rtl::client_to_screen(&shared.gui, hwnd, lo(lparam), hi(lparam))
            };
            send(ctx, memory, hwnd, WM_CONTEXTMENU, hwnd, make_long(sx, sy));
            0
        }
        WM_QUERYENDSESSION | WM_QUERYOPEN => 1,
        _ => 0,
    }
}

const WM_QUERYENDSESSION: u32 = 0x0011;
const WM_QUERYOPEN: u32 = 0x0013;

fn fill_client(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    hwnd: u32,
    brush: u32,
) {
    let (cw, ch) = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(client_size)
        .unwrap_or((0, 0));
    let fill = {
        let shared = ctx.shared.borrow();
        let attrs = shared
            .gdi
            .dcs
            .get(&hdc)
            .map(|dc| dc.attrs.clone())
            .unwrap_or_default();
        shared.gdi.fill_of(&attrs, brush)
    };
    gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let rect = dctx.rect(0, 0, cw, ch);
        target.fill_rect(rect, &fill, gfx::R2_COPYPEN, dctx.brush_origin(), dctx.mono);
    });
}

pub fn begin_paint(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    ps: u32,
) -> u32 {
    let (update, erase, top_offset) = {
        let mut shared = ctx.shared.borrow_mut();
        let shared = &mut *shared;
        let Some(window) = shared.gui.window(hwnd) else {
            return 0;
        };
        let update = window.update.clone();
        let erase = window.erase;
        let offset = dc_geometry(&shared.gui, hwnd, true)
            .map(|(_, ox, oy, _)| (ox, oy))
            .unwrap_or((0, 0));
        if let Some(window) = shared.gui.window_mut(hwnd) {
            window.update = Region::empty();
            window.erase = false;
        }
        // Its caret is hidden while it paints, as Windows hides it from
        // BeginPaint to EndPaint (#630).
        let gui = &mut shared.gui;
        if gui.caret.0 == hwnd && gui.caret_paint != hwnd {
            gui.caret_paint = hwnd;
            gui.caret_hides += 1;
            gui.caret.5 = false;
        }
        (update, erase, offset)
    };
    let mut paint_region = update.clone();
    paint_region.offset(top_offset.0, top_offset.1);
    // (Mirrored for a WS_EX_LAYOUTRTL window, #805.)
    let hdc = crate::win32::gdi::mirror::window_dc(&mut ctx.shared.borrow_mut(), DcTarget::Window {
        hwnd,
        client: true,
        paint: Some(paint_region),
    });
    // What the program drew on the screen DC goes where the window
    // repaints, as on Windows (#955).
    {
        let mut shared = ctx.shared.borrow_mut();
        if !shared.gdi.ink.is_empty() {
            if let Some(region) = crate::win32::gdi::system_region(&shared, hdc) {
                if shared.gdi.ink.forget(&region) {
                    shared.gui.mark_layer_dirty();
                }
            }
        }
    }
    let erased = if erase {
        send(ctx, memory, hwnd, WM_ERASEBKGND, hdc, 0) != 0
    } else {
        true
    };
    if ps != 0 {
        // PAINTSTRUCT in the process's layout: hdc, fErase, rcPaint, and
        // the reserved rest zeroed. (rcPaint in a mirrored window's own
        // coordinates, #811.)
        let bounds = ctx.shared.borrow().gui.window(hwnd).map_or(update.bounds(), |w| rtl::client_rect_flip(w, update.bounds()));
        let view = crate::win32::x64::View::new(memory, &crate::win32::x64::PAINTSTRUCT, ps);
        view.set(memory, 0, hdc);
        view.set(memory, 1, (!erased) as u32);
        let _ = write_rect(memory, view.at(2), bounds);
        let _ = memory.write_bytes(view.at(3), &[0u8; 40]);
    }
    hdc
}

pub fn end_paint(ctx: &ApiContext, hwnd: u32, hdc: u32) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gdi.dcs.remove(&hdc);
    // The caret BeginPaint hid shows again (if nothing else hides it).
    let gui = &mut shared.gui;
    if gui.caret_paint == hwnd && hwnd != 0 {
        gui.caret_paint = 0;
        if gui.caret.0 == hwnd && gui.caret_hides > 0 {
            gui.caret_hides -= 1;
            gui.caret.5 = gui.caret_hides == 0;
        }
    }
    crate::win32::see_through::update_holes(&mut shared, hwnd);
}

// ── Input routing ────────────────────────────────────────────────────────

/// The MK_ flags of a mouse message made now (the keyboard's state as
/// the button or move happened).
pub fn key_flags(gui: &GuiState) -> u32 {
    let keys = &gui.async_keys;
    let mut flags = 0;
    if keys[0x01] & 0x80 != 0 {
        flags |= 0x1;
    }
    if keys[0x02] & 0x80 != 0 {
        flags |= 0x2;
    }
    if keys[0x10] & 0x80 != 0 {
        flags |= 0x4;
    }
    if keys[0x11] & 0x80 != 0 {
        flags |= 0x8;
    }
    if keys[0x04] & 0x80 != 0 {
        flags |= 0x10;
    }
    flags
}

/// The enabled top-level window that should receive input instead of a
/// window disabled by a modal dialog.
fn modal_popup_for(gui: &GuiState, top: u32) -> Option<u32> {
    gui.windows
        .iter()
        .rev()
        .find(|w| w.owner == top && w.visible && w.style & WS_CHILD == 0 && !w.disabled)
        .map(|w| w.hwnd)
}

/// GetKeyState's answer for a key whose state byte is `state`: the SHORT
/// 0xFF80 when it is down (the byte's 0x80 sign-extended, as Windows
/// gives it), with bit 0 when it is toggled on. Programs test either bit:
/// Qt's key mapper asks `GetKeyState(VK_LCONTROL) & 0x80`, and with only
/// 0x8000 set it saw no Ctrl, Alt or Shift held at all (#34): Ctrl+S
/// typed an S and Alt+F4 never reached DefWindowProc.
fn key_state_value(state: u8) -> u32 {
    (if state & 0x80 != 0 { 0xFFFF_FF80 } else { 0 }) | (state & 1) as u32
}

use crate::win32::keystate::side_state;

/// A key message's lParam for `vk` pressed once: repeat count 1, the
/// key's scan code in bits 16-23 (programs such as Qt's look their key
/// map up by it) and bit 24 for the keys of the extended set (the
/// separate arrow and editing keys, keypad /, the logo keys). Alt, release
/// and previous-state bits are the caller's.
pub fn key_lparam(vk: u32) -> u32 {
    // (The left and right Shift, Ctrl and Alt: each side's key, #830.)
    let scan = match vk {
        0xA0 => 0x2A,
        0xA1 => 0x36,
        0xA2 | 0xA3 => 0x1D,
        0xA4 | 0xA5 => 0x38,
        // (The logo and menu keys: E0 5B, E0 5C, E0 5D.)
        0x5B..=0x5D => vk,
        _ => crate::win32::xp_user::scan_of(vk) & 0xFF,
    };
    let extended = matches!(vk, 0x21..=0x28 | 0x2C | 0x2D | 0x2E | 0x5B..=0x5D | 0x6F | 0x90 | 0xA3 | 0xA5);
    1 | scan << 16 | u32::from(extended) << 24
}

/// Convert one raw input event into a queued message. Returns `true` when a
/// message was produced.
pub(crate) fn route_input(ctx: &ApiContext, memory: &mut dyn GuestMemory, event: RawInput) -> bool {
    match event {
        RawInput::Move { x, y } | RawInput::Button { x, y, .. } => {
            ctx.shared.borrow_mut().gui.cursor = (x, y);
            let (button, down) = match event {
                RawInput::Button { button, down, .. } => (Some(button), down),
                _ => (None, false),
            };
            if let Some(button) = button {
                let vk = [0x01u32, 0x02, 0x04][button.min(2) as usize];
                crate::win32::keystate::at_once(&mut ctx.shared.borrow_mut().gui, vk, down);
            }
            let capture = ctx.shared.borrow().gui.capture;
            let captured = capture != 0 && is_window(ctx, capture);
            let (target, hit) = if captured {
                (capture, HTCLIENT)
            } else {
                let top = top_level_at(&ctx.shared.borrow().gui, x, y);
                let Some(top) = top else {
                    // Over none of its windows (#699).
                    pointer_gone(&mut ctx.shared.borrow_mut().gui);
                    return false;
                };
                let disabled = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(top)
                    .map(|w| w.disabled)
                    .unwrap_or(false);
                if disabled {
                    // Over a window a modal dialog disabled: the arrow (as
                    // DefWindowProc gives for HTERROR).
                    ctx.shared.borrow_mut().gui.shown.set_cursor_handle(crate::win32::cursor::Shape::Arrow.handle());
                    if button.is_some() && down {
                        let popup = modal_popup_for(&ctx.shared.borrow().gui, top);
                        if let Some(popup) = popup {
                            activate(ctx, memory, popup, 2);
                        }
                    }
                    return false;
                }
                let mut target = child_at(&ctx.shared.borrow().gui, top, x, y);
                let mut hit;
                loop {
                    let disabled = ctx
                        .shared
                        .borrow()
                        .gui
                        .window(target)
                        .map(|w| w.disabled)
                        .unwrap_or(false);
                    if disabled {
                        return false;
                    }
                    hit = send(ctx, memory, target, WM_NCHITTEST, 0, make_long(x, y)) as i32;
                    if hit == HTTRANSPARENT {
                        let parent = ctx
                            .shared
                            .borrow()
                            .gui
                            .window(target)
                            .filter(|w| w.style & WS_CHILD != 0)
                            .map(|w| w.parent)
                            .unwrap_or(0);
                        if parent == 0 {
                            return false;
                        }
                        target = parent;
                        continue;
                    }
                    break;
                }
                (target, hit)
            };
            let msg_base = match (button, down) {
                (None, _) => 0,
                (Some(0), true) => 1,
                (Some(0), false) => 2,
                (Some(1), true) => 4,
                (Some(1), false) => 5,
                (Some(_), true) => 7,
                (Some(_), false) => 8,
            };
            if down && button.is_some() {
                // Mouse activation.
                let top = ctx
                    .shared
                    .borrow()
                    .gui
                    .top_level_for(target)
                    .unwrap_or(target);
                let active = ctx.shared.borrow().gui.active_hwnd;
                let is_menu = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(top)
                    .map(|w| w.class == "#32768")
                    .unwrap_or(false);
                // A press on a child tells its parent first, and the
                // parent's parent, up to the top-level window
                // (WM_PARENTNOTIFY with the button's message and the
                // pointer's place in that window): before
                // WM_MOUSEACTIVATE. #882, run 50393678413.
                let mut at = target;
                loop {
                    let up = {
                        let shared = ctx.shared.borrow();
                        shared.gui.window(at).filter(|w| w.style & WS_CHILD != 0 && w.ex_style & WS_EX_NOPARENTNOTIFY == 0 && w.parent != 0).map(|w| (w.parent, rtl::screen_to_client(&shared.gui, w.parent, x, y)))
                    };
                    let Some((parent, (px, py))) = up else { break };
                    send(ctx, memory, parent, WM_PARENTNOTIFY, WM_MOUSEMOVE + msg_base, make_long(px, py));
                    at = parent;
                }
                // (WM_MOUSEACTIVATE for a press on a child window, in the
                // active window too: #882, run 50393678413. A press on
                // the active top-level window itself asks nothing: #895,
                // run 50468784227.)
                if !is_menu && (top != active || target != top) {
                    let result = send(
                        ctx,
                        memory,
                        target,
                        WM_MOUSEACTIVATE,
                        top,
                        make_long(hit, (WM_MOUSEMOVE + msg_base) as i32),
                    );
                    if top != active && result != 3 && result != 4 {
                        activate(ctx, memory, top, 2);
                    }
                    if result == 4 || result == 2 {
                        return false;
                    }
                }
            }
            // While a window has the mouse captured, the cursor is left as
            // it is (Windows sends no WM_SETCURSOR then).
            if !captured {
                let _ = send(
                    ctx,
                    memory,
                    target,
                    WM_SETCURSOR,
                    target,
                    make_long(hit, (WM_MOUSEMOVE + msg_base) as i32),
                );
            }
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            pointer_moved(&mut shared.gui, target, hit, x, y, now);
            let flags = key_flags(&shared.gui);
            if button.is_some() && std::env::var_os("OTW_TRACE_INPUT").is_some() {
                let class = shared.gui.window(target).map(|w| w.class.clone()).unwrap_or_default();
                eprintln!("[input] button {:?} {} at {x},{y} -> {target:#x} {class:?} hit {hit} (captured {captured}, flags {flags:#x}, thread {})", button, if down { "down" } else { "up" }, memory.current_thread());
            }
            let mut message = if hit == HTCLIENT {
                // (A mirrored window's x from its right edge, #811.)
                let (cx, cy) = rtl::screen_to_client(&shared.gui, target, x, y);
                GuestMessage {
                    hwnd: target,
                    message: WM_MOUSEMOVE + msg_base,
                    wparam: flags,
                    lparam: make_long(cx, cy),
                }
            } else {
                GuestMessage {
                    hwnd: target,
                    message: WM_NCMOUSEMOVE + msg_base,
                    wparam: hit as u32,
                    lparam: make_long(x, y),
                }
            };
            if down && button.is_some() {
                let now = shared.ticks();
                let (last_hwnd, last_msg, lx, ly, time) = shared.gui.last_click;
                let class_dbl = {
                    let class = shared
                        .gui
                        .window(target)
                        .map(|w| w.class.clone())
                        .unwrap_or_default();
                    shared
                        .gui
                        .classes
                        .iter()
                        .find(|c| c.name.eq_ignore_ascii_case(&class))
                        .map(|c| c.style & 0x8 != 0)
                        .unwrap_or(false)
                };
                let double = last_hwnd == target
                    && last_msg == message.message
                    && (x - lx).abs() <= 4
                    && (y - ly).abs() <= 4
                    && now.saturating_sub(time) <= 500;
                if double && (class_dbl || hit != HTCLIENT) {
                    message.message += 2;
                    shared.gui.last_click = (0, 0, 0, 0, 0);
                } else {
                    shared.gui.last_click = (target, message.message, x, y, now);
                }
            }
            if message.message == WM_MOUSEMOVE || message.message == WM_NCMOUSEMOVE {
                // Coalesce consecutive moves to the same window.
                if let Some(last) = shared.gui.queue.back_mut() {
                    if last.hwnd == message.hwnd && last.message == message.message {
                        *last = message;
                        return true;
                    }
                }
            }
            shared.gui.message_pos = (x, y);
            shared.gui.queue.push_back(message);
            true
        }
        RawInput::Wheel { x, y, delta, horizontal } => {
            // To the window under the pointer (Windows' "scroll inactive
            // windows when I hover over them"), whichever window has the
            // mouse captured (#998: Windows Server 2022 and 2025,
            // user940.c `994`, run 50504955567: SetCapture(A), the wheel
            // over B is B's; a dropped combo list's capture, over the
            // field the combo's, over the dialog the dialog's); over no
            // window of the program, none. DefWindowProc passes it up to
            // the parents.
            let mut shared = ctx.shared.borrow_mut();
            let capture = shared.gui.capture;
            let Some(top) = top_level_at(&shared.gui, x, y) else {
                return false;
            };
            let target = child_at(&shared.gui, top, x, y);
            if shared.gui.window(target).is_none_or(|w| w.disabled) {
                return false;
            }
            let flags = key_flags(&shared.gui);
            if std::env::var_os("OTW_TRACE_INPUT").is_some() {
                let class = shared.gui.window(target).map(|w| w.class.clone()).unwrap_or_default();
                eprintln!("[input] wheel {delta} at {x},{y} -> {target:#x} {class:?} (capture {capture:#x}, focus {:#x}, thread {})", shared.gui.focus_hwnd, memory.current_thread());
            }
            shared.gui.message_pos = (x, y);
            shared.gui.queue.push_back(GuestMessage {
                hwnd: target,
                message: if horizontal { WM_MOUSEHWHEEL } else { WM_MOUSEWHEEL },
                wparam: (delta.clamp(-32768, 32767) as i16 as u16 as u32) << 16 | flags,
                lparam: make_long(x, y),
            });
            true
        }
        // The user switched the layout: a request for the window with the
        // keyboard, in order with the keys (DefWindowProc takes it,
        // `kbdapi`). Without a window, the program just has it.
        RawInput::Layout { hkl, flags, from } => {
            let mut shared = ctx.shared.borrow_mut();
            let target = if shared.gui.focus_hwnd != 0 { shared.gui.focus_hwnd } else { shared.gui.active_hwnd };
            if target == 0 || shared.gui.window(target).is_none() {
                shared.gui.keyboard_layout = hkl;
                shared.gui.shown.set_layout(hkl);
                return false;
            }
            // Until it answers, it types in the one it had (#692): one
            // that refuses keeps it, though the system's moved on.
            if shared.gui.keyboard_layout == 0 {
                shared.gui.keyboard_layout = if from != 0 { from } else { crate::win32::kbdlayout::current() };
            }
            shared.gui.queue.push_back(GuestMessage { hwnd: target, message: crate::win32::kbdapi::WM_INPUTLANGCHANGEREQUEST, wparam: flags, lparam: hkl });
            true
        }
        RawInput::Key { vk, down, ch, origin, given } => {
            let mut shared = ctx.shared.borrow_mut();
            // The program's layout: the key's scan code is where it has
            // the key (#694), and a key the desktop typed ahead in another
            // one (a switch the program refused, #702) is its again.
            let hkl = match shared.gui.keyboard_layout {
                0 => crate::win32::kbdlayout::current(),
                hkl => hkl,
            };
            // A dead key there leaves its accent for the next key, which
            // takes it even when the desktop types in the program's layout
            // again by then (#715).
            let (vk, chars, dead) = match origin {
                Some(origin) if origin.hkl != hkl || shared.gui.retyped_dead != 0 => {
                    let mut pending = shared.gui.retyped_dead;
                    let typed = crate::win32::kbdapi::retype(hkl, origin, vk, down, ch, &mut pending);
                    shared.gui.retyped_dead = pending;
                    // The desktop's accent of a dead key typed again here.
                    let Some(typed) = typed else { return false };
                    (typed.vk, typed.chars, typed.dead)
                }
                _ => (vk, ch.into_iter().collect(), None),
            };
            // The keyboard's state now; GetKeyState's follows when the
            // program takes the message (`keystate`). A left or right
            // Shift, Ctrl or Alt is VK_SHIFT, VK_CONTROL or VK_MENU in its
            // message, its side in the lParam (#830).
            let key = vk & 0xFF;
            crate::win32::keystate::routed(&mut shared.gui, key, down);
            let vk = crate::win32::keystate::generic(key);
            let alt = shared.gui.async_keys[0x12] & 0x80 != 0;
            let ctrl = shared.gui.async_keys[0x11] & 0x80 != 0;
            let target = if shared.gui.focus_hwnd != 0 {
                shared.gui.focus_hwnd
            } else {
                shared.gui.active_hwnd
            };
            if std::env::var_os("OTW_TRACE_INPUT").is_some() {
                let class = shared.gui.window(target).map(|w| w.class.clone()).unwrap_or_default();
                eprintln!("[input] key {vk:#x} {} -> {target:#x} {class:?} (thread {})", if down { "down" } else { "up" }, memory.current_thread());
            }
            if target == 0 {
                return false;
            }
            let sys = (alt && !ctrl) || vk == 0x79 || (vk == 0x12);
            if down && vk != 0x12 && vk != 0x79 {
                shared.gui.alt_alone = false;
            }
            if down && vk == 0x12 && shared.gui.keys[0x12] & 0x80 != 0 && !shared.gui.alt_alone {
                // First Alt press: armed by DefWindowProc on WM_SYSKEYDOWN.
            }
            let message = match (down, sys) {
                (true, false) => WM_KEYDOWN,
                (false, false) => WM_KEYUP,
                (true, true) => WM_SYSKEYDOWN,
                (false, true) => WM_SYSKEYUP,
            };
            // (A key a program typed: the scan code and extended flag it
            // gave, #848.)
            let mut lparam = crate::win32::kbdapi::key_lparam_given(hkl, key, given);
            if alt {
                lparam |= 1 << 29;
            }
            if !down {
                // (Virtual key 0 has no state: its release tells of no
                // key that was down, as Windows has it.)
                lparam |= if vk == 0 { 0x8000_0000 } else { 0xC000_0000 };
            }
            let message = GuestMessage { hwnd: target, message, wparam: vk, lparam };
            shared.gui.queue.push_back(message);
            // What the message does not say waits with it. A key a
            // program typed: GetKeyState's left or right Shift, Ctrl or
            // Alt goes by the flag, which the lParam need not tell. A
            // key-down: which key press it is; its characters wait under
            // it, told from the next key's by it whatever scan code both
            // have (none, as programs often type them).
            let side = given.and_then(|(_, extended)| crate::win32::keystate::given_side(key, extended));
            if down {
                shared.gui.key_presses = shared.gui.key_presses.wrapping_add(1).max(1);
            }
            let key = if down { shared.gui.key_presses } else { 0 };
            crate::win32::keystate::queued(&mut shared.gui, &message, side, key);
            if down {
                let char_message = if sys { WM_SYSCHAR } else { WM_CHAR };
                for ch in chars {
                    let msg = GuestMessage { hwnd: target, message: char_message, wparam: ch, lparam };
                    shared.gui.pending_chars.push_back(crate::win32::PendingChar { msg, key });
                }
                // A dead key: WM_DEADCHAR (WM_SYSDEADCHAR) with its accent.
                if let Some(accent) = dead {
                    let msg = GuestMessage { hwnd: target, message: if sys { WM_SYSDEADCHAR } else { WM_DEADCHAR }, wparam: accent, lparam };
                    shared.gui.pending_chars.push_back(crate::win32::PendingChar { msg, key });
                }
            }
            true
        }
    }
}

/// Drop the characters a key typed into `hwnd` left for TranslateMessage
/// (its scan code in `lparam`): the key's message was refused by a
/// WH_KEYBOARD hook (#801).
pub fn drop_key_chars(gui: &mut crate::win32::GuiState, hwnd: u32, lparam: u32) {
    // (The key-down taken from the input: that key press's.)
    if let Some(press) = crate::win32::keystate::translated(gui, hwnd, Some(lparam)) {
        gui.pending_chars.retain(|m| m.key != press);
        return;
    }
    let same = |m: &crate::win32::PendingChar| m.hwnd == hwnd && m.lparam & 0x00FF_0000 == lparam & 0x00FF_0000;
    if let Some(position) = gui.pending_chars.iter().position(same) {
        // (That key press's: not the next key's with the same scan code.)
        let key = gui.pending_chars[position].key;
        while gui.pending_chars.get(position).is_some_and(|m| m.key == key && same(m)) {
            gui.pending_chars.remove(position);
        }
    }
}

/// TranslateMessage's work for a key message of `hwnd` (with `lparam`, its
/// scan code; None: any key of the window's): the characters the key
/// typed, next in the queue: one, or a dead key's accent and the
/// character that did not go with it (#715). Whether there were any.
pub fn post_key_chars(gui: &mut crate::win32::GuiState, hwnd: u32, lparam: Option<u32>) -> bool {
    // The key-down the program took from the input: the characters of
    // that key press, whichever others wait (an earlier key's that were
    // never asked for; the next key's, with the same scan code or none).
    if let Some(press) = crate::win32::keystate::translated(gui, hwnd, lparam) {
        let chars: Vec<GuestMessage> = gui.pending_chars.iter().filter(|m| m.key == press).map(|m| m.msg).collect();
        gui.pending_chars.retain(|m| m.key != press);
        for &message in chars.iter().rev() {
            gui.posted.push_front(message);
        }
        return !chars.is_empty();
    }
    let same = |m: &crate::win32::PendingChar, lparam: Option<u32>| m.hwnd == hwnd && lparam.is_none_or(|l| m.lparam & 0x00FF_0000 == l & 0x00FF_0000);
    let Some(position) = gui.pending_chars.iter().position(|m| same(m, lparam)) else {
        return false;
    };
    let first = gui.pending_chars.remove(position).expect("found");
    let mut chars = vec![first];
    // The key's others: right behind it, from the same key press (the
    // next key's are its own, though a program's SendInput gave both the
    // same scan code, or none, #848).
    while gui.pending_chars.get(position).is_some_and(|m| m.key == first.key && same(m, Some(first.lparam))) {
        chars.push(gui.pending_chars.remove(position).expect("found"));
    }
    for message in chars.into_iter().rev() {
        gui.posted.push_front(message.msg);
    }
    true
}

// ── Message retrieval ────────────────────────────────────────────────────

/// Whether a window's messages go to `thread`'s message loop: each thread
/// gets the messages of the windows it created.
pub fn owned_by(gui: &GuiState, hwnd: u32, thread: u32) -> bool {
    hwnd == 0 || gui.window(hwnd).is_none_or(|w| w.thread == 0 || w.thread == thread)
}

/// Whether `thread` has messages waiting (posted, queued, quit, a due
/// timer or a window to paint).
pub fn messages_for(gui: &GuiState, now: u64, thread: u32) -> bool {
    gui.posted.iter().chain(&gui.queue).any(|m| owned_by(gui, m.hwnd, thread))
        || gui.thread_posted.iter().any(|(t, _)| *t == thread)
        || gui.sent.iter().any(|s| !s.taken && gui.window(s.hwnd).is_some_and(|w| w.thread == thread))
        || gui.sent.iter().any(|s| s.from == thread && s.callback.is_some() && s.result.is_some())
        || input_waits_for(gui, thread)
        || activation_waits_for(gui, thread)
        || deactivation_waits_for(gui, thread)
        || (gui.quit && (gui.quit_thread == 0 || gui.quit_thread == thread))
        || gui.timers.iter().any(|t| t.due <= now && timer_for(gui, t, thread))
        || hover_for(gui, thread).is_some_and(|due| due <= now)
}

/// When the first of `thread`'s window timers is due (ticks), if it has
/// any (a hover it tracks counts).
pub fn next_timer_due(gui: &GuiState, thread: u32) -> Option<u64> {
    gui.timers.iter().filter(|t| timer_for(gui, t, thread)).map(|t| t.due).chain(hover_for(gui, thread)).min()
}

/// What a GetMessage or PeekMessage call takes: messages of the window
/// `hwnd` (and its children; 0: any) numbered `min..=max` (both 0: any).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MessageFilter {
    pub hwnd: u32,
    pub min: u32,
    pub max: u32,
}

impl MessageFilter {
    /// Whether a message numbered `message` is in the range.
    fn wants(&self, message: u32) -> bool {
        self.min == 0 && self.max == 0 || (self.min..=self.max).contains(&message)
    }

    /// Whether the window timer `timer` gives this call its WM_TIMER.
    fn takes_timer(&self, timer: &GuestTimer) -> bool {
        (self.hwnd == 0 || timer.hwnd == self.hwnd) && self.wants(WM_TIMER)
    }
}

/// [`messages_for`], for a GetMessage call with this filter: only what
/// [`fetch_message`] would take, or must handle (sent messages, input to
/// route, WM_QUIT). With a message for another of the thread's windows
/// waiting, a
/// GetMessage for its one window (.NET's SystemEvents thread, on its
/// broadcast window) must sleep, not look again at once (#440).
pub fn messages_for_filter(gui: &GuiState, now: u64, thread: u32, filter: MessageFilter) -> bool {
    let MessageFilter { hwnd, min, max } = filter;
    gui.posted.iter().chain(&gui.queue).any(|m| owned_by(gui, m.hwnd, thread) && matches_filter(m, hwnd, min, max, gui))
        || gui.thread_posted.iter().any(|(t, m)| *t == thread && matches_filter(m, hwnd, min, max, gui))
        || gui.sent.iter().any(|s| !s.taken && gui.window(s.hwnd).is_some_and(|w| w.thread == thread))
        || gui.sent.iter().any(|s| s.from == thread && s.callback.is_some() && s.result.is_some())
        || input_waits_for(gui, thread)
        || activation_waits_for(gui, thread)
        || deactivation_waits_for(gui, thread)
        || (gui.quit && (gui.quit_thread == 0 || gui.quit_thread == thread))
        || gui.timers.iter().any(|t| t.due <= now && timer_for(gui, t, thread) && filter.takes_timer(t))
        || hover_for_filter(gui, thread, filter).is_some_and(|due| due <= now)
}

/// Whether the taskbar's activation (or restore) waits for `thread`, the
/// thread of the window it is for (#683): a thread waiting in
/// MsgWaitForMultipleObjects (Firefox's main thread) wakes for it.
fn activation_waits_for(gui: &GuiState, thread: u32) -> bool {
    gui.pending_activate.is_some_and(|hwnd| owned_by(gui, hwnd, thread))
}

/// Whether the program's loss of the foreground waits for `thread`, the
/// thread of its active window (#713): WM_ACTIVATE, WM_ACTIVATEAPP and
/// WM_KILLFOCUS run that window's procedure, which on Windows runs on the
/// window's own thread. Firefox's other threads pump messages too; when
/// one of them took it after a drag, Gecko ran its main window's
/// deactivation off the main thread and died (MOZ_RELEASE_ASSERT
/// NS_IsMainThread, or a null event queue in nsThread::DispatchToQueue).
pub fn deactivation_waits_for(gui: &GuiState, thread: u32) -> bool {
    gui.pending_deactivate && owned_by(gui, gui.active_hwnd, thread)
}

/// [`next_timer_due`], for a GetMessage call with this filter.
pub fn next_timer_due_for(gui: &GuiState, thread: u32, filter: MessageFilter) -> Option<u64> {
    gui.timers.iter().filter(|t| timer_for(gui, t, thread) && filter.takes_timer(t)).map(|t| t.due).chain(hover_for_filter(gui, thread, filter)).min()
}

fn timer_for(gui: &GuiState, timer: &GuestTimer, thread: u32) -> bool {
    (timer.thread == 0 || timer.thread == thread) && owned_by(gui, timer.hwnd, thread)
}

fn matches_filter(message: &GuestMessage, hwnd: u32, min: u32, max: u32, gui: &GuiState) -> bool {
    // (HWND)-1: only the messages posted to no window (PostThreadMessage).
    if hwnd == u32::MAX {
        if message.hwnd != 0 {
            return false;
        }
    } else if hwnd != 0 && message.hwnd != hwnd && !is_descendant(gui, message.hwnd, hwnd) {
        return false;
    }
    if min == 0 && max == 0 {
        return true;
    }
    message.message >= min && message.message <= max
}

/// Core of GetMessageA/PeekMessageA. Returns the message, or `None` when
/// nothing is available (only for non-blocking peeks).
pub fn fetch_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    min: u32,
    max: u32,
    remove: bool,
    block: bool,
) -> Option<GuestMessage> {
    let mut idle_rounds = 0u32;
    let thread = memory.current_thread();
    loop {
        // The thread answers (`procs`: not "not responding").
        crate::win32::procs::pumped(ctx, memory, thread);
        advance_timed_script(ctx, memory);
        // Messages other threads sent to this thread's windows come first.
        deliver_sent(ctx, memory);
        // Then the callbacks of messages this one sent with
        // SendMessageCallback that were answered.
        send_callbacks(ctx, memory);
        // Sound played meanwhile (MM_WOM_DONE to a window).
        crate::win32::dlls::registry::poll(ctx, &mut *memory);
        if memory.stopping() {
            return Some(GuestMessage {
                hwnd: 0,
                message: WM_QUIT,
                wparam: 0,
                lparam: 0,
            });
        }
        // Another program came to the front: the active window's thread
        // hears it (#713).
        let deactivate = {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            deactivation_waits_for(gui, thread) && std::mem::take(&mut gui.pending_deactivate)
        };
        if deactivate {
            deactivate_program(ctx, memory);
        }
        // The screen changed size: this thread's windows hear of it.
        display_changed(ctx, memory);
        // Pending activation requested by the host (taskbar), taken by
        // the thread that owns the window: its window procedure runs on
        // that thread, as on Windows (Firefox's other threads pump
        // messages too, and Gecko crashed when its main window's restore
        // ran on one of them, #683).
        let pending = {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            match gui.pending_activate {
                Some(target) if owned_by(gui, target, thread) => {
                    gui.pending_activate = None;
                    Some((target, std::mem::take(&mut gui.pending_restore)))
                }
                _ => None,
            }
        };
        if let Some((target, restore)) = pending {
            if is_window(ctx, target) {
                let minimized = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(target)
                    .map(|w| w.minimized)
                    .unwrap_or(false);
                // Only the taskbar's activation brings a minimized window
                // back (#698).
                if minimized && restore {
                    // As Windows' taskbar does: WM_SYSCOMMAND SC_RESTORE,
                    // whose DefWindowProc restores it (#683).
                    send(ctx, memory, target, WM_SYSCOMMAND, 0xF120, 0);
                }
                activate(ctx, memory, target, 1);
            }
        }
        // A key or mouse message from the input queue that goes past the
        // thread's WH_KEYBOARD or WH_MOUSE hooks first (#801).
        let mut hooked_input = None;
        {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            let position = gui.thread_posted.iter().position(|(t, m)| *t == thread && matches_filter(m, hwnd, min, max, gui));
            if let Some(position) = position {
                let message = gui.thread_posted[position].1;
                if remove {
                    gui.thread_posted.remove(position);
                }
                return Some(message);
            }
            'queues: for queue_index in 0..2 {
                let queue = if queue_index == 0 {
                    &gui.posted
                } else {
                    &gui.queue
                };
                let position = queue
                    .iter()
                    .position(|m| matches_filter(m, hwnd, min, max, gui) && owned_by(gui, m.hwnd, thread));
                if let Some(position) = position {
                    let message = if queue_index == 0 {
                        gui.posted[position]
                    } else {
                        gui.queue[position]
                    };
                    if remove {
                        if queue_index == 0 {
                            gui.posted.remove(position);
                        } else {
                            gui.queue.remove(position);
                            // Input taken: GetKeyState follows it.
                            crate::win32::keystate::taken(gui, &message);
                        }
                    }
                    if queue_index == 1 && crate::win32::inputhook::input_hooked(gui, thread, message.message) {
                        hooked_input = Some(message);
                        break 'queues;
                    }
                    return Some(message);
                }
            }
        }
        if let Some(message) = hooked_input {
            if !crate::win32::inputhook::input_refused(ctx, memory, message, remove) {
                return Some(message);
            }
            // Refused: gone from the queue, PM_NOREMOVE or not, with a
            // key's characters (Wine's accept_hardware_message).
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            if !remove {
                if let Some(position) = gui.queue.iter().position(|m| *m == message) {
                    gui.queue.remove(position);
                    crate::win32::keystate::taken(gui, &message);
                }
            }
            if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                drop_key_chars(gui, message.hwnd, message.lparam);
            }
            continue;
        }
        // Raw input is converted lazily, one event at a time, by the
        // thread it is for, once the low-level hooks let it go (#801,
        // #803).
        crate::win32::llhook::release(ctx, memory);
        let event = take_input_for(ctx, thread);
        if let Some(event) = event {
            route_input(ctx, memory, event);
            continue;
        }
        let quit = {
            let shared = ctx.shared.borrow();
            let mine = shared.gui.quit_thread == 0 || shared.gui.quit_thread == thread;
            (shared.gui.quit && mine).then_some(shared.gui.quit_code)
        };
        if let Some(code) = quit {
            if remove {
                ctx.shared.borrow_mut().gui.quit = false;
            }
            return Some(GuestMessage {
                hwnd: 0,
                message: WM_QUIT,
                wparam: code,
                lparam: 0,
            });
        }
        let wants_paint = min == 0 && max == 0 || (min..=max).contains(&WM_PAINT);
        if wants_paint {
            let target = next_paint(&mut ctx.shared.borrow_mut(), hwnd, thread);
            if let Some(target) = target {
                return Some(GuestMessage {
                    hwnd: target,
                    message: WM_PAINT,
                    wparam: 0,
                    lparam: 0,
                });
            }
        }
        // A pointer that rested on a window tracked for hover (#699).
        {
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            if let Some(message) = take_hover(&mut shared.gui, now, thread, MessageFilter { hwnd, min, max }, remove) {
                return Some(message);
            }
        }
        let wants_timer = min == 0 && max == 0 || (min..=max).contains(&WM_TIMER);
        if wants_timer {
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            let due = shared
                .gui
                .timers
                .iter()
                .position(|t| t.due <= now && (hwnd == 0 || t.hwnd == hwnd) && timer_for(&shared.gui, t, thread));
            if let Some(index) = due {
                let timer = shared.gui.timers[index];
                if remove {
                    shared.gui.timers[index].due = now + timer.interval.max(10) as u64;
                }
                drop(shared);
                // An id that does not fit (a 64-bit program's pointer) goes
                // to the program whole, as a posted message's wParam does
                // (#307).
                crate::win32::x64::in_flight(ctx, timer.hwnd, WM_TIMER, timer.id, u64::from(timer.proc_va));
                return Some(GuestMessage {
                    hwnd: timer.hwnd,
                    message: WM_TIMER,
                    wparam: timer.id as u32,
                    lparam: timer.proc_va,
                });
            }
        }
        if !block {
            if idle_rounds == 0 {
                memory.pump(false);
                idle_rounds += 1;
                let has_more = {
                    let shared = ctx.shared.borrow();
                    !shared.gui.input.is_empty()
                        || !shared.gui.queue.is_empty()
                        || !shared.gui.posted.is_empty()
                        || activation_waits_for(&shared.gui, thread)
                        || deactivation_waits_for(&shared.gui, thread)
                };
                if has_more {
                    continue;
                }
            }
            return None;
        }
        // Nothing to do: other threads of the program run, then wait for
        // host input or the next timer.
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            idle_rounds = 0;
            continue;
        }
        if !memory.has_host() && !memory.is_worker() && feed_script(ctx) {
            idle_rounds = 0;
            continue;
        }
        if !memory.has_host() && !memory.is_worker() && !ctx.shared.borrow().helper && !ctx.shared.borrow().gui.script_lent {
            let idle_limit = std::env::var("OTW_IDLE_EXIT")
                .ok()
                .and_then(|v| v.parse::<u32>().ok());
            idle_rounds += 1;
            if let Some(limit) = idle_limit {
                if idle_rounds >= limit {
                    let mut shared = ctx.shared.borrow_mut();
                    shared.gui.idle_exits += 1;
                    drop(shared);
                    crate::win32::user::dump_screenshot(ctx);
                    return Some(GuestMessage {
                        hwnd: 0,
                        message: WM_QUIT,
                        wparam: 0,
                        lparam: 0,
                    });
                }
            }
        }
        // Ended from outside (its user logged off): the kernel ends it as
        // soon as this call returns.
        if crate::win32::kobj::terminated(ctx.shared.borrow().pid) {
            return Some(GuestMessage { hwnd: 0, message: WM_QUIT, wparam: 0, lparam: 0 });
        }
        let started = std::time::Instant::now();
        crate::win32::procs::waits(ctx, thread);
        if memory.parks_for_messages() {
            // Sleep without the process's lock until a message can have
            // come. The pump below only slept a millisecond, and the wait
            // after it slept up to 10 ms more with the lock held: VLC's
            // Qt thread in GetMessageW held vlc.exe's lock 60-70% of the
            // time, and its decoder threads queued for it (#176).
            crate::win32::sync::park_for_messages(ctx, memory, thread, MessageFilter { hwnd, min, max });
            continue;
        }
        memory.sync_memory();
        memory.pump(true);
        // The X11 pump can return at once; never spin while idle. Wake up in
        // time for the next timer.
        let idle = {
            let shared = ctx.shared.borrow();
            !input_waits_for(&shared.gui, thread)
                && shared.gui.queue.is_empty()
                && shared.gui.posted.is_empty()
                && !shared.gui.is_dirty()
        };
        if idle && started.elapsed() < std::time::Duration::from_millis(5) {
            let next_timer = {
                let shared = ctx.shared.borrow();
                let now = shared.ticks();
                shared
                    .gui
                    .timers
                    .iter()
                    .map(|t| t.due.saturating_sub(now))
                    .min()
            };
            let wait = next_timer.unwrap_or(10).clamp(1, 10);
            // Without the process's lock: any other thread of the program
            // that made a call meanwhile (malloc, a wait) waited up to
            // 10 ms for an idle thread's sleep (#204).
            let _doing = std::doing("wait: idle in GetMessage");
            crate::kernel::lock::unlocked(|| {
                memory.sync_memory();
                std::thread::sleep(std::time::Duration::from_millis(wait))
            });
            memory.sync_memory();
        }
    }
}

/// A timed scripted wait (`t n`) that is over lets the script go on even
/// while the program keeps busy (timers, painting).
fn advance_timed_script(ctx: &ApiContext, memory: &dyn GuestMemory) {
    let timed_out = ctx.shared.borrow().gui.script_until.is_some_and(|until| std::time::Instant::now() >= until);
    if timed_out && !memory.has_host() {
        while feed_script(ctx) {
            let shared = ctx.shared.borrow();
            if shared.gui.script_wait > 0 || shared.gui.script_until.is_some() {
                break;
            }
        }
    }
}

/// How often the scripted input's `f` step looks at the foreground window.
const FOREGROUND_POLL_MS: u64 = 100;

/// What one look of a waiting step of the script (`f`, `c`, `p`) found.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Look {
    /// Not yet: what is left of the step, to look again.
    Again(String),
    /// Met (or not a step): the script goes on.
    Done,
    /// The time is up: told; the script goes on as written, or with
    /// `OTW_INPUT_FAIL_FAST` it ends here ([`drop_after_out_of_time`]).
    OutOfTime,
}

/// One look of the scripted step `f text [seconds]` at the foreground
/// window (`(class, title)`, None: none): what is left of the step, to look
/// again in [`FOREGROUND_POLL_MS`], or the window is there, or the time
/// is up. A fixed `t n` before a key meant for a dialog let the
/// keys go to the window under it when the dialog came late on a busy
/// host, and the run never ended (#408).
pub(crate) fn foreground_step(command: &str, foreground: Option<(&str, &str)>) -> Look {
    let mut parts = command.split_whitespace().skip(1);
    let text = parts.next().unwrap_or("");
    let seconds = parts.next().and_then(|s| s.parse::<f64>().ok()).unwrap_or(30.0);
    let there = foreground.is_some_and(|(class, title)| !text.is_empty() && (class.eq_ignore_ascii_case(text) || title.starts_with(text)));
    if std::env::var_os("OTW_TRACE_INPUT").is_some() && (there || seconds <= 0.0) {
        eprintln!("[script] f {text}: {:?} in the foreground", foreground);
    }
    if there {
        return Look::Done;
    }
    if seconds <= 0.0 {
        eprintln!("[script] f {text}: not in the foreground in time ({foreground:?} is)");
        return Look::OutOfTime;
    }
    let left = (seconds - FOREGROUND_POLL_MS as f64 / 1000.0).max(0.0);
    Look::Again(format!("f {text} {left:.1}"))
}

/// How often the scripted input's screen steps (`c`, `p`) look at the
/// screen.
const SCREEN_POLL_MS: u64 = 250;

/// The pixels a screen step (`c`, `p`) counts in its rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScreenTest {
    /// `c`: those that differ from the script's mark (its last `s`).
    Changed,
    /// `p RRGGBB`: those of this colour.
    Colour(u32),
    /// `p <N`: those darker than N (red + green + blue below N: text).
    Darker(u32),
}

/// A screen step of the scripted input: wait until at least `min` pixels
/// of the rectangle pass `test`, `seconds` at most.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScreenWait {
    pub rect: [i32; 4],
    pub test: ScreenTest,
    pub min: usize,
    pub seconds: f64,
}

/// `c x y w h min [seconds]` or `p x y w h colour min [seconds]` (colour
/// `RRGGBB` or `<N`), the seconds 60 if not given; None if it is not one.
pub(crate) fn parse_screen_wait(command: &str) -> Option<ScreenWait> {
    let parts: Vec<&str> = command.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    let (test, rest) = match parts[0] {
        "c" => (ScreenTest::Changed, &parts[5..]),
        "p" => {
            let colour = parts.get(5)?;
            let test = match colour.strip_prefix('<') {
                Some(level) => ScreenTest::Darker(level.parse().ok()?),
                None => ScreenTest::Colour(u32::from_str_radix(colour.trim_start_matches('#'), 16).ok()? & 0xFF_FFFF),
            };
            (test, parts.get(6..)?)
        }
        _ => return None,
    };
    let mut rect = [0; 4];
    for (i, v) in rect.iter_mut().enumerate() {
        *v = parts[i + 1].parse().ok()?;
    }
    let min = rest.first()?.parse().ok()?;
    let seconds = match rest.get(1) {
        Some(s) => s.parse().ok()?,
        None => 60.0,
    };
    if rest.len() > 2 {
        return None;
    }
    Some(ScreenWait { rect, test, min, seconds })
}

/// How many pixels of `screen` in the step's rectangle pass its test
/// (`mark`: what `c` compares with; a pixel the mark does not have
/// counts as changed).
pub(crate) fn screen_count(wait: &ScreenWait, screen: &Surface, mark: Option<&Surface>) -> usize {
    let [x, y, w, h] = wait.rect;
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = (x.saturating_add(w).min(screen.width), y.saturating_add(h).min(screen.height));
    let mut count = 0;
    for row in y0..y1 {
        for column in x0..x1 {
            let pixel = screen.pixels[(row * screen.width + column) as usize] & 0xFF_FFFF;
            count += usize::from(match wait.test {
                ScreenTest::Changed => match mark {
                    Some(mark) if column < mark.width && row < mark.height => mark.pixels[(row * mark.width + column) as usize] & 0xFF_FFFF != pixel,
                    _ => true,
                },
                ScreenTest::Colour(colour) => pixel == colour,
                ScreenTest::Darker(level) => (pixel >> 16 & 0xFF) + (pixel >> 8 & 0xFF) + (pixel & 0xFF) < level,
            });
        }
    }
    count
}

/// One look of a screen step (`c`, `p`) at the screen: what is left of
/// the step, to look again in [`SCREEN_POLL_MS`], or enough pixels pass
/// (or it is not a step: skipped), or the time is up (told; the test's
/// own checks fail). A fixed `t n`
/// before a screenshot was not enough on a loaded host: ILSpy's tree and
/// search were drawn after the screenshot (#476). The time left counts
/// the looks, so a program too busy to look for input does not use it up.
pub(crate) fn screen_step(command: &str, screen: &Surface, mark: Option<&Surface>) -> Look {
    let Some(wait) = parse_screen_wait(command) else {
        eprintln!("[script] {command}: not a screen step; the script goes on");
        return Look::Done;
    };
    let count = screen_count(&wait, screen, mark);
    let trace = std::env::var_os("OTW_TRACE_INPUT").is_some();
    if count >= wait.min {
        if trace {
            eprintln!("[script] {command}: {count} pixels");
        }
        return Look::Done;
    }
    if wait.seconds <= 0.0 {
        eprintln!("[script] {command}: {count} pixels in time, not {}", wait.min);
        return Look::OutOfTime;
    }
    let left = (wait.seconds - SCREEN_POLL_MS as f64 / 1000.0).max(0.0);
    let keep = if wait.test == ScreenTest::Changed { 6 } else { 7 };
    let head: Vec<&str> = command.split_whitespace().take(keep).collect();
    Look::Again(format!("{} {left:.2}", head.join(" ")))
}

/// Whether a script's step out of time ends the script
/// (`OTW_INPUT_FAIL_FAST=1`, set by the real-program tests), rather than
/// letting it go on step by step, each waiting out its own deadline:
/// ILSpy's test, its steps 300-900 s each, held a job slot for its whole
/// hour when ILSpy drew nothing (#745).
fn fail_fast() -> bool {
    std::env::var_os("OTW_INPUT_FAIL_FAST").is_some_and(|v| !v.is_empty() && v != "0")
}

/// What is left of a script after a step ran out of time, with
/// `OTW_INPUT_FAIL_FAST`: its screenshots (`s`, taken at once, for the
/// test's checks to fail on) and its `q`. Returns how many steps went.
pub(crate) fn drop_after_out_of_time(script: &mut std::collections::VecDeque<String>) -> usize {
    let before = script.len();
    script.retain(|step| matches!(step.split_whitespace().next(), Some("s" | "q")));
    before - script.len()
}

/// Where to write the step that ended a script (`OTW_INPUT_FAIL_FILE`,
/// with `OTW_INPUT_FAIL_FAST`), if anywhere.
fn fail_file() -> Option<String> {
    std::env::var("OTW_INPUT_FAIL_FILE").ok().filter(|path| !path.is_empty())
}

/// A step of the script ran out of time: the script goes on as written,
/// or (`fail_fast`: `OTW_INPUT_FAIL_FAST`) ends here, and the step is
/// written to `fail_file` (`OTW_INPUT_FAIL_FILE`): a test whose program
/// ends only through the script's last keys (a WPF window closed with
/// Escape) learns there that it will not, and fails at once rather than
/// waiting out its own deadline for the program's end (#758).
pub(crate) fn out_of_time(gui: &mut GuiState, command: &str, fail_fast: bool, fail_file: Option<&str>) {
    if !fail_fast {
        eprintln!("[script] {command}: out of time; the script goes on");
        return;
    }
    let dropped = drop_after_out_of_time(script(gui));
    eprintln!("[script] {command}: out of time; the script ends here (OTW_INPUT_FAIL_FAST): {dropped} steps after it dropped, its screenshots taken and its q kept");
    if let Some(path) = fail_file {
        let _ = std::fs::write(path, format!("{command}\n"));
    }
}

/// Scripted input for headless runs (`OTW_INPUT`), e.g.
/// `m 100 120; d; m 200 220; u; k 65 a; w 2; s /tmp/shot.ppm`:
/// `t n` waits n seconds (and goes on even while the program is busy),
/// `m x y` move (`m #id x y`: to x, y in the foreground window's
/// control with that id, as [`control_point`] finds it), `d`/`u` left button, `rd`/`ru` right button, `k vk [ch]`
/// key press and release, `w n` wait n idle rounds, `s path` screenshot,
/// `f text [n]` wait (up to n seconds, 30 if not given) until the
/// foreground window has the class `text` or a title that starts so
/// (a dialog a key opens comes up when it comes up: #408), `q` end OTW
/// (every program) at once.
/// Screen steps wait for the program to have drawn something, up to n
/// seconds (60 if not given), rather than a fixed time (#476):
/// `c x y w h min [n]` until at least `min` pixels of the rectangle differ
/// from the screen at the last `s` (`s` without a path only takes that
/// mark; with no mark, the screen as the step starts), and
/// `p x y w h colour min [n]` until at least `min` of them are `colour`
/// (`RRGGBB`) or, as `<N`, darker than N (red + green + blue: text).
/// Out of time, they say so and the script goes on; with
/// `OTW_INPUT_FAIL_FAST=1` (`f` too) only its `s` and `q` steps do, at
/// once (#745), and `OTW_INPUT_FAIL_FILE`, if set, gets the step (#758).
/// Returns true if an event was fed.
pub fn feed_script(ctx: &ApiContext) -> bool {
    // Lent to a program this one started, until that ends (or, while this
    // one's window is the foreground one, until that looks for input).
    if !crate::win32::spawn::reclaim_script(ctx) && !crate::win32::spawn::take_back_unclaimed(ctx) {
        return false;
    }
    let mut shared = ctx.shared.borrow_mut();
    script(&mut shared.gui);
    if shared.gui.script_wait > 0 {
        shared.gui.script_wait -= 1;
        return true;
    }
    if let Some(until) = shared.gui.script_until {
        if std::time::Instant::now() < until {
            drop(shared);
            // Without the process's lock: a thread on a CPU of its own
            // (OTW_PARALLEL_THREADS=1, bare metal) cannot make a call
            // while it is held, and the thread feeding the script loops
            // here for the whole timed step. NSIS's installing thread
            // made one call every `t` of the script, the 5 s of a step,
            // and Notepad++'s setup ran out of script before it had
            // installed (#415).
            crate::kernel::lock::unlocked(|| std::thread::sleep(std::time::Duration::from_millis(5)));
            return true;
        }
        shared.gui.script_until = None;
    }
    let Some(command) = shared.gui.script.as_mut().and_then(|s| s.pop_front()) else {
        return false;
    };
    // Input goes to the foreground window's process (#134).
    let pid = shared.pid;
    if let Some(to) = crate::win32::kobj::with(|k| crate::win32::spawn::script_destination(k, pid, &command)) {
        drop(shared);
        crate::win32::spawn::hand_over(ctx, to, command);
        return true;
    }
    if command.split_whitespace().next() == Some("f") {
        let foreground = crate::win32::kobj::with(|k| k.foreground_top_level());
        match foreground_step(&command, foreground.as_ref().map(|(class, title)| (class.as_str(), title.as_str()))) {
            Look::Again(again) => {
                // Not yet: look again in a while, a timed wait as `t`.
                script(&mut shared.gui).push_front(again);
                shared.gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(FOREGROUND_POLL_MS));
            }
            Look::OutOfTime => out_of_time(&mut shared.gui, &command, fail_fast(), fail_file().as_deref()),
            Look::Done => {}
        }
        return true;
    }
    if matches!(command.split_whitespace().next(), Some("c" | "p")) {
        let screen = screen_of(&shared);
        if shared.gui.script_mark.is_none() {
            shared.gui.script_mark = Some(screen.clone());
        }
        match screen_step(&command, &screen, shared.gui.script_mark.as_ref()) {
            Look::Again(again) => {
                script(&mut shared.gui).push_front(again);
                shared.gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(SCREEN_POLL_MS));
            }
            Look::OutOfTime => out_of_time(&mut shared.gui, &command, fail_fast(), fail_file().as_deref()),
            Look::Done => {}
        }
        return true;
    }
    if std::env::var_os("OTW_TRACE_INPUT").is_some() {
        eprintln!("[script] {command}");
    }
    let queued = shared.gui.input.len();
    let parts: Vec<&str> = command.split_whitespace().collect();
    if matches!(parts.first().copied(), Some("d" | "rd" | "k" | "kd")) {
        step_shot(&shared);
    }
    let num = |i: usize| -> i32 {
        parts
            .get(i)
            .map(|p| {
                if let Some(h) = p.strip_prefix("0x") {
                    i32::from_str_radix(h, 16).unwrap_or(0)
                } else {
                    p.parse().unwrap_or(0)
                }
            })
            .unwrap_or(0)
    };
    let (x, y) = script_pointer(&shared.gui);
    match parts.first().copied().unwrap_or("") {
        "m" if parts.get(1).is_some_and(|p| p.starts_with('#')) => {
            let id = parts[1][1..].strip_prefix("0x").map_or_else(|| parts[1][1..].parse().ok(), |h| u32::from_str_radix(h, 16).ok());
            let top = crate::win32::kobj::with(|k| k.foreground.hwnd);
            match id.and_then(|id| control_point(&shared.gui, top, id, num(2), num(3))) {
                Some((x, y)) => {
                    if std::env::var_os("OTW_TRACE_INPUT").is_some() {
                        eprintln!("[script] {command}: at {x},{y}");
                    }
                    shared.gui.input.push_back(RawInput::Move { x, y });
                }
                None => eprintln!("[script] {command}: no such control in the foreground window {top:#x}; the script goes on"),
            }
        }
        "m" => shared.gui.input.push_back(RawInput::Move {
            x: num(1),
            y: num(2),
        }),
        "d" => shared.gui.input.push_back(RawInput::Button {
            x,
            y,
            button: 0,
            down: true,
        }),
        "u" => shared.gui.input.push_back(RawInput::Button {
            x,
            y,
            button: 0,
            down: false,
        }),
        "rd" => shared.gui.input.push_back(RawInput::Button {
            x,
            y,
            button: 1,
            down: true,
        }),
        "ru" => shared.gui.input.push_back(RawInput::Button {
            x,
            y,
            button: 1,
            down: false,
        }),
        "kd" | "ku" | "k" => {
            let vk = num(1) as u32;
            let ch = parts.get(2).and_then(|c| match c.strip_prefix('#') {
                Some(code) => code.parse::<u32>().ok(),
                None => c.chars().next().map(|c| c as u32),
            });
            if parts[0] != "ku" {
                shared
                    .gui
                    .input
                    .push_back(RawInput::Key { vk, down: true, ch, origin: None, given: None });
            }
            if parts[0] != "kd" {
                shared.gui.input.push_back(RawInput::Key {
                    vk,
                    down: false,
                    ch: None,
                    origin: None,
                    given: None,
                });
            }
        }
        // `kl SCAN HKL`: a key (set 1 scan code, no modifiers) the desktop
        // translated in the layout HKL, as it types ahead after a switch
        // (#702).
        "kl" => {
            let (scan, hkl) = (num(1) as u8, num(2) as u32);
            let layout = crate::win32::kbdlayout::of(hkl);
            let vk = layout.virtual_key(scan).unwrap_or(0);
            let ch = layout.typed(scan, crate::win32::kbdlayout::Level::default()).map(|t| t.char() as u32);
            let origin = Some(crate::win32::KeyOrigin { hkl, scan, ..Default::default() });
            shared.gui.input.push_back(RawInput::Key { vk, down: true, ch, origin, given: None });
            shared.gui.input.push_back(RawInput::Key { vk, down: false, ch: None, origin, given: None });
        }
        // `l HKL`: the user switched the keyboard layout (#505).
        "l" => {
            let hkl = num(1) as u32;
            shared.gui.input.push_back(RawInput::Layout { hkl, flags: crate::win32::kbdapi::request_flags(hkl, false), from: 0 });
        }
        "w" => shared.gui.script_wait = num(1).max(0) as u32,
        "t" => {
            shared.gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(num(1).max(0) as u64));
        }
        "s" => {
            let path = parts.get(1).map(|p| p.to_string()).unwrap_or_default();
            drop(shared);
            debug_windows(ctx);
            let screen = screen_of(&ctx.shared.borrow());
            if !path.is_empty() {
                write_ppm(&screen, &path);
            }
            // What a later `c` step compares with.
            ctx.shared.borrow_mut().gui.script_mark = Some(screen);
            return true;
        }
        "q" => {
            // End OTW itself, with every program (a headless run done).
            drop(shared);
            crate::win32::sync::log_all_waits(ctx);
            crate::win32::registry::flush();
            eprintln!("[script] quit");
            std::process::exit(0);
        }
        _ => {}
    }
    // Let the cursor follow scripted moves for button events.
    if let Some(RawInput::Move { x, y }) = shared.gui.input.back().copied() {
        shared.gui.cursor = (x, y);
    }
    // The low-level hooks are asked about the step's input first (#803).
    if queued < shared.gui.input.len() && (crate::win32::llhook::any() || !shared.gui.held.is_empty()) {
        let made: Vec<RawInput> = shared.gui.input.drain(queued..).collect();
        for event in made {
            crate::win32::llhook::hold_or_push(&mut shared.gui, event, crate::win32::llhook::Info::default());
        }
    }
    true
}

/// Where the script's pointer is for a button step (`d`, `u`, `rd`,
/// `ru`): at the last pointer event it queued that the program has not
/// taken yet, else at the cursor. The cursor is where the last event the
/// program took left it, and the script runs ahead of the program (a
/// screen step is met by what a button's down drew while its up is still
/// queued): taking that up put the cursor back where the click was, and
/// the next click, read from the cursor, landed there and not where the
/// script had moved to since. ILSpy's toolbar click (`m 630 70; d; u`)
/// opened the File menu at 30, 41 again, and the script waited 300 s for
/// a search pane that never came (#492).
pub(crate) fn script_pointer(gui: &GuiState) -> (i32, i32) {
    // (Input held for the low-level hooks comes after the queue's, #803.)
    gui.held
        .iter()
        .map(|(event, _)| event)
        .rev()
        .chain(gui.input.iter().rev())
        .find_map(|event| match *event {
            RawInput::Move { x, y } | RawInput::Button { x, y, .. } | RawInput::Wheel { x, y, .. } => Some((x, y)),
            RawInput::Key { .. } | RawInput::Layout { .. } => None,
        })
        .unwrap_or(gui.cursor)
}

/// Where a scripted move to a control goes (`m #id x y`): the point x, y
/// in the child window with control id `id` of top-level window `top`
/// (of any top-level window when `top` is 0), on the screen; a visible
/// one before a hidden one. None when there is no such control. A
/// script clicks a dialog's controls wherever its font laid them out
/// (#644: IrfanView's Print Preview, in dialog units of its font).
pub(crate) fn control_point(gui: &GuiState, top: u32, id: u32, x: i32, y: i32) -> Option<(i32, i32)> {
    let control = gui
        .windows
        .iter()
        .filter(|w| w.style & WS_CHILD != 0 && w.id == id)
        .filter(|w| top == 0 || origin_in_top(gui, w.hwnd).is_some_and(|(t, _, _)| t == top))
        .min_by_key(|w| !w.visible)?;
    let rect = window_screen_rect(gui, control.hwnd);
    Some((rect.left + x, rect.top + y))
}

/// With `OTW_SHOT_STEPS` naming a directory, the screen as each scripted
/// button or key press is about to go in (what the script clicks or
/// types into), written there as `PID-NNNN.ppm` when it differs from the
/// last one written: a record of every dialog a real-program test goes
/// through, to compare before and after a change to their layout.
fn step_shot(shared: &SharedState) {
    static LAST: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
    static COUNT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    let Some(dir) = std::env::var_os("OTW_SHOT_STEPS") else {
        return;
    };
    let screen = screen_of(shared);
    let hash = screen.pixels.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &p| (h ^ u64::from(p)).wrapping_mul(0x100_0000_01b3));
    if LAST.swap(hash, core::sync::atomic::Ordering::Relaxed) == hash {
        return;
    }
    let n = COUNT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    write_ppm(&screen, &format!("{}/{}-{n:04}.ppm", dir.to_string_lossy(), shared.pid));
}

/// Write a PPM of all top-level windows composited on a teal desktop when
/// `OTW_SCREENSHOT` names a file. Used for headless verification.
pub fn dump_screenshot(ctx: &ApiContext) {
    debug_windows(ctx);
    let Ok(path) = std::env::var("OTW_SCREENSHOT") else {
        return;
    };
    write_screenshot(ctx, &path);
}

/// With `OTW_DEBUG_WINDOWS` set, prints every window, class and menu.
fn debug_windows(ctx: &ApiContext) {
    if std::env::var_os("OTW_DEBUG_WINDOWS").is_some() {
        let shared = ctx.shared.borrow();
        for w in &shared.gui.windows {
            eprintln!(
                "[window] {:#x} id={:#x} class={:?} title={:?} parent={:#x} owner={:#x} rect=({},{} {}x{}) style={:#010x} ex={:#x} visible={} min={} max={} menu={:#x} proc={:#x} update={:?}",
                w.hwnd, w.id, w.class, w.title, w.parent, w.owner, w.x, w.y, w.width, w.height, w.style, w.ex_style, w.visible, w.minimized, w.maximized, w.menu, w.wndproc, w.update.bounds()
            );
        }
        for class in &shared.gui.classes {
            eprintln!("[class] {:?} proc={:#x}", class.name, class.wndproc);
        }
        let mut menus: Vec<_> = shared.gui.menus.iter().collect();
        menus.sort_by_key(|(handle, _)| **handle);
        for (handle, menu) in menus {
            let items: Vec<String> = menu
                .items
                .iter()
                .map(|item| format!("{}#{:x}{}", String::from_utf16_lossy(&item.text), item.id, if item.submenu != 0 { format!(">{:#x}", item.submenu) } else { String::new() }))
                .collect();
            eprintln!("[menu] {handle:#x} {items:?}");
        }
    }
}

/// ChildWindowFromPointEx's CWP_SKIPINVISIBLE, CWP_SKIPDISABLED and
/// CWP_SKIPTRANSPARENT.
pub const CWP_SKIPINVISIBLE: u32 = 1;
pub const CWP_SKIPDISABLED: u32 = 2;
pub const CWP_SKIPTRANSPARENT: u32 = 4;

/// ChildWindowFromPointEx(parent, (x, y) in its client area, flags): the
/// child of `parent` (its own children only) at the point, the first in
/// Z order the flags do not skip; `parent` when none is there; 0 when the
/// point is outside its client area.
pub fn child_window_from_point(gui: &GuiState, parent: u32, x: i32, y: i32, flags: u32) -> u32 {
    let Some(window) = gui.window(parent) else {
        return 0;
    };
    let (cw, ch) = client_size(window);
    if !Rect::new(0, 0, cw, ch).contains(x, y) {
        return 0;
    }
    for child in children(gui, parent).into_iter().rev() {
        let Some(w) = gui.window(child) else {
            continue;
        };
        if (flags & CWP_SKIPINVISIBLE != 0 && !w.visible) || (flags & CWP_SKIPDISABLED != 0 && w.disabled) || (flags & CWP_SKIPTRANSPARENT != 0 && w.ex_style & crate::win32::see_through::WS_EX_TRANSPARENT != 0) {
            continue;
        }
        // (A mirrored parent's client x and its children's from its right
        // edge, #811.)
        if Rect::sized(w.x, w.y, w.width, w.height).contains(x, y) {
            return child;
        }
    }
    parent
}

/// Composite all visible top-level windows into a PPM file.
pub fn write_screenshot(ctx: &ApiContext, path: &str) {
    write_screenshot_of(&ctx.shared.borrow(), path);
}

/// All visible top-level windows of a program composed on a teal
/// desktop, as the desktop does: each with its OpenGL or DirectComposition
/// layer (#214, #266), inside its window region (#259), and those that
/// show what is behind them blended over it (#288); what it drew on the
/// screen DC over them (#955).
pub fn screen_of(shared: &SharedState) -> Surface {
    let (w, h) = shared.gui.screen;
    let mut screen = Surface::new(w, h, 24);
    let whole = screen.bounds();
    crate::win32::gdi::screen::compose_area(shared, whole, &mut screen);
    screen
}

/// [`write_screenshot`] of a program's state.
pub fn write_screenshot_of(shared: &SharedState, path: &str) {
    write_ppm(&screen_of(shared), path);
}

/// A screen as a PPM file.
fn write_ppm(screen: &Surface, path: &str) {
    let (w, h) = (screen.width, screen.height);
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for &pixel in &screen.pixels {
        out.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
    }
    let _ = std::fs::write(path, out);
}

/// Dispatch one message to its window procedure.
pub fn dispatch_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    message: GuestMessage,
) -> u32 {
    if std::env::var_os("OTW_TRACE_MSG").is_some() {
        eprintln!(
            "[msg] dispatch {:#x} {:#06x} w={:#x} l={:#x}",
            message.hwnd, message.message, message.wparam, message.lparam
        );
    }
    if message.message == WM_TIMER && message.lparam != 0 {
        let now = ctx.shared.borrow().ticks() as u32;
        // A 64-bit program's id whole (#307).
        let (id, _) = crate::win32::x64::message_params(ctx, message.hwnd, WM_TIMER, message.wparam, message.lparam);
        return memory
            .call_guest_wide(
                message.lparam,
                &[u64::from(message.hwnd), u64::from(WM_TIMER), id, u64::from(now)],
            )
            .unwrap_or(0) as u32;
    }
    if message.hwnd == 0 {
        return 0;
    }
    // (Dispatched, not sent: no WH_CALLWNDPROC hooks, #793.)
    let result = deliver(ctx, memory, message.hwnd, message.message, message.wparam, message.lparam, false);
    if message.message == crate::win32::kbdapi::WM_INPUTLANGCHANGEREQUEST {
        // Taken or refused: the desktop types in what it has now (#692).
        crate::win32::kbdapi::request_answered(ctx);
    }
    if message.message == WM_PAINT {
        // A window procedure that ignored WM_PAINT must not loop forever.
        let pending = ctx
            .shared
            .borrow()
            .gui
            .window(message.hwnd)
            .map(|w| !w.update.is_empty())
            .unwrap_or(false);
        if pending {
            let ps = scratch(ctx, 80);
            let hdc = begin_paint(ctx, memory, message.hwnd, ps);
            end_paint(ctx, message.hwnd, hdc);
            free_scratch(ctx, ps);
        }
    }
    result
}

// ── Modal tracking loops ─────────────────────────────────────────────────

/// The next raw input event, noting when it came (GetLastInputInfo).
/// The thread whose message loop turns raw input `event` into a message,
/// None when any may. A mouse event goes to the thread of the window under
/// the pointer (or of the one with the mouse captured): making its message
/// calls that window's procedure (WM_NCHITTEST, WM_SETCURSOR,
/// WM_MOUSEACTIVATE), and a window procedure runs on its window's thread,
/// as Windows sends these. Taken by whichever thread looked for messages
/// first, they ran Qt's window procedure on a thread of VLC's that was not
/// Qt's (#137). Keys and the wheel are only queued: any thread may.
pub fn input_thread(gui: &GuiState, event: &RawInput) -> Option<u32> {
    let (x, y) = match *event {
        RawInput::Move { x, y } | RawInput::Button { x, y, .. } => (x, y),
        _ => return None,
    };
    let capture = gui.capture;
    let target = if capture != 0 && gui.window(capture).is_some() {
        capture
    } else {
        child_at(gui, top_level_at(gui, x, y)?, x, y)
    };
    gui.window(target).map(|w| w.thread).filter(|&thread| thread != 0 && crate::win32::tid::alive(thread))
}

/// Whether the next raw input event is `thread`'s to route.
fn input_waits_for(gui: &GuiState, thread: u32) -> bool {
    gui.input.front().is_some_and(|event| input_thread(gui, event).is_none_or(|owner| owner == thread))
}

/// The next raw input event, if it is `thread`'s to route (`input_thread`).
pub fn take_input_for(ctx: &ApiContext, thread: u32) -> Option<RawInput> {
    if !input_waits_for(&ctx.shared.borrow().gui, thread) {
        return None;
    }
    take_input(ctx)
}

pub fn take_input(ctx: &ApiContext) -> Option<RawInput> {
    let mut shared = ctx.shared.borrow_mut();
    let event = shared.gui.pop_input();
    if event.is_some() {
        shared.gui.last_input = shared.ticks();
        // Input: the program is not idle (#412).
        shared.gui.wait_idle_rounds = 0;
    }
    event
}

/// Wait for the next raw input event while a modal loop owns the mouse.
/// Returns `None` if the process is stopping.
pub fn next_raw_input(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
) -> Option<RawInput> {
    next_raw_input_until(ctx, memory, |_| false)
}

/// The next raw input event while the left button is held (a press on a
/// caption, a frame or a scroll bar being followed). `None` once it is
/// up: another of the program's threads may have taken the release from
/// the input and made it a message (any thread looking for messages takes
/// input), and waiting for it here would drag the window until the next
/// click.
pub fn next_raw_input_held(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<RawInput> {
    next_raw_input_until(ctx, memory, left_button_up)
}

fn left_button_up(gui: &GuiState) -> bool {
    gui.keys[0x01] & 0x80 == 0
}

/// What a modal loop's wait for input with a timer ended with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Waited {
    Input(RawInput),
    /// The time went by without input (a host is attached): the loop's
    /// timer (ole32's drag loop moves on every 50 ms, #665).
    Tick,
    /// The process is stopping, or (no host) the script ran out.
    Stopped,
}

/// The next raw input event while a modal loop owns the mouse, or Tick
/// once `timeout_us` went by without one (with a host attached).
pub fn next_raw_input_timed(ctx: &ApiContext, memory: &mut dyn GuestMemory, timeout_us: u64) -> Waited {
    let until = crate::win32::clock::uptime_us().saturating_add(timeout_us);
    match next_raw_input_by(ctx, memory, |_| false, Some(until)) {
        Some(event) => Waited::Input(event),
        None if !memory.stopping() && memory.has_host() && crate::win32::clock::uptime_us() >= until => Waited::Tick,
        None => Waited::Stopped,
    }
}

fn right_button_up(gui: &GuiState) -> bool {
    gui.keys[0x02] & 0x80 == 0
}

/// How far (each way, SM_CXDRAG and SM_CYDRAG) the pointer goes with a
/// button held before a press is a drag.
pub const DRAG_WIDTH: i32 = 4;
pub const DRAG_HEIGHT: i32 = 4;

/// DragDetect's loop (#742), for `button` (0 left, 1 right) pressed at
/// screen point `at`: true once the pointer leaves the SM_CXDRAG x
/// SM_CYDRAG rectangle around it with the button held; false when the
/// button is let go (or another pressed), Esc is pressed, or the button is
/// already up. As user32's (and comctl32's list view's own, for the right
/// button), it takes the mouse input meanwhile: the release and the moves
/// are never messages. Mouse messages already queued for the thread come
/// first, as PeekMessage would give them.
pub fn drag_detect(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: (i32, i32), button: u8) -> bool {
    let near = |(x, y): (i32, i32)| (at.0 - DRAG_WIDTH..at.0 + DRAG_WIDTH).contains(&x) && (at.1 - DRAG_HEIGHT..at.1 + DRAG_HEIGHT).contains(&y);
    let (up, downs) = if button == 1 { (WM_RBUTTONUP, [WM_LBUTTONDOWN, WM_MBUTTONDOWN]) } else { (WM_LBUTTONUP, [WM_RBUTTONDOWN, WM_MBUTTONDOWN]) };
    let thread = memory.current_thread();
    loop {
        let queued = {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            let position = gui.queue.iter().position(|m| (WM_MOUSEMOVE..=WM_MBUTTONDBLCLK).contains(&m.message) && owned_by(gui, m.hwnd, thread));
            position.and_then(|p| gui.queue.remove(p)).map(|m| (m.message, rtl::client_to_screen(gui, m.hwnd, lo(m.lparam), hi(m.lparam))))
        };
        let Some((message, point)) = queued else { break };
        match message {
            WM_MOUSEMOVE if !near(point) => return true,
            m if m == up || downs.contains(&m) => return false,
            _ => {}
        }
    }
    let stop: fn(&GuiState) -> bool = if button == 1 { right_button_up } else { left_button_up };
    while let Some(event) = next_raw_input_by(ctx, memory, stop, None) {
        match event {
            RawInput::Move { x, y } if !near((x, y)) => return true,
            RawInput::Button { button: b, down, .. } if b == button && !down => return false,
            RawInput::Button { down: true, .. } => return false,
            RawInput::Key { vk: 0x1B, down: true, .. } => return false,
            _ => {}
        }
    }
    false
}

/// What a loop following the left button held gets next (a list view's
/// marquee, #764).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// The pointer moved to this screen point.
    Move(i32, i32),
    /// The time went by without input (a host is attached): the loop's
    /// timer (the marquee scrolls held past the list's edge).
    Tick,
    /// The button was let go or another pressed, or the process is
    /// stopping, or (no host) the input ran out.
    Released,
}

/// The next event while the left button is held, waiting at most
/// `timeout_us`, taken as DragDetect's loop takes them: the thread's
/// mouse messages already queued first, then the raw input; the moves
/// and the release are never messages.
pub fn next_held(ctx: &ApiContext, memory: &mut dyn GuestMemory, timeout_us: u64) -> Held {
    let thread = memory.current_thread();
    loop {
        let queued = {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            let position = gui.queue.iter().position(|m| (WM_MOUSEMOVE..=WM_MBUTTONDBLCLK).contains(&m.message) && owned_by(gui, m.hwnd, thread));
            position.and_then(|p| gui.queue.remove(p)).map(|m| (m.message, rtl::client_to_screen(gui, m.hwnd, lo(m.lparam), hi(m.lparam))))
        };
        match queued {
            Some((WM_MOUSEMOVE, (x, y))) => return Held::Move(x, y),
            Some(_) => return Held::Released,
            None => break,
        }
    }
    let until = crate::win32::clock::uptime_us().saturating_add(timeout_us);
    loop {
        match next_raw_input_by(ctx, memory, left_button_up, Some(until)) {
            Some(RawInput::Move { x, y }) => return Held::Move(x, y),
            Some(RawInput::Button { .. }) => return Held::Released,
            Some(_) => {}
            None if !memory.stopping() && memory.has_host() && !left_button_up(&ctx.shared.borrow().gui) && crate::win32::clock::uptime_us() >= until => return Held::Tick,
            None => return Held::Released,
        }
    }
}

fn next_raw_input_until(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    stop: fn(&GuiState) -> bool,
) -> Option<RawInput> {
    next_raw_input_by(ctx, memory, stop, None)
}

fn next_raw_input_by(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    stop: fn(&GuiState) -> bool,
    until_us: Option<u64>,
) -> Option<RawInput> {
    loop {
        if memory.stopping() || stop(&ctx.shared.borrow().gui) {
            return None;
        }
        // (Once the low-level hooks let it go, #801, #803.)
        crate::win32::llhook::release(ctx, memory);
        let event = take_input(ctx);
        if let Some(event) = event {
            let mut shared = ctx.shared.borrow_mut();
            match event {
                RawInput::Move { x, y } => shared.gui.cursor = (x, y),
                RawInput::Button { x, y, button, down } => {
                    shared.gui.cursor = (x, y);
                    let vk = [0x01u32, 0x02, 0x04][button.min(2) as usize];
                    crate::win32::keystate::at_once(&mut shared.gui, vk, down);
                }
                // Taken by the modal loop, never a message: both states
                // follow at once.
                RawInput::Key { vk, down, .. } => crate::win32::keystate::at_once(&mut shared.gui, vk, down),
                RawInput::Wheel { x, y, .. } => shared.gui.cursor = (x, y),
                // A switch during the loop: the program has it at once.
                RawInput::Layout { hkl, .. } => {
                    shared.gui.keyboard_layout = hkl;
                    shared.gui.shown.set_layout(hkl);
                }
            }
            return Some(event);
        }
        // Keep painting while the modal loop runs.
        flush_paints(ctx, memory);
        if !memory.has_host() {
            if feed_script(ctx) {
                continue;
            }
            // Input held for a low-level hook of another thread (#803).
            if !ctx.shared.borrow().gui.held.is_empty() {
                crate::win32::user::deliver_sent(ctx, memory);
                crate::kernel::lock::unlocked(|| std::thread::sleep(std::time::Duration::from_millis(1)));
                continue;
            }
            return None;
        }
        // A modal loop (a menu, a window being moved) waits for input as
        // GetMessage does: the thread answers, it is not "Not
        // responding" (an icon's menu left open, #556).
        crate::win32::procs::waits(ctx, memory.current_thread());
        if until_us.is_some_and(|until| crate::win32::clock::uptime_us() >= until) {
            return None;
        }
        memory.pump(true);
    }
}

/// The scripted input (`OTW_INPUT`), read on first use.
pub fn script(gui: &mut GuiState) -> &mut std::collections::VecDeque<String> {
    gui.script.get_or_insert_with(|| {
        let text = std::env::var("OTW_INPUT").unwrap_or_default();
        text.split(';').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect()
    })
}

/// A host display is attached, or scripted input is still pending.
pub fn interactive(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    if memory.has_host() {
        return true;
    }
    // A program its parent lent the script to takes it up when it first
    // looks for input; a box or a dialog is that (#142: Firefox's stub
    // installer, whose message loop only peeks and waits alertably, put
    // up its failure box with the script still lent, waiting in the
    // kernel objects with nothing in it, and waited for it forever).
    crate::win32::spawn::reclaim_script(ctx);
    let shared = ctx.shared.borrow();
    let pending = match &shared.gui.script {
        Some(script) => !script.is_empty() || shared.gui.script_wait > 0 || shared.gui.script_until.is_some(),
        None => std::env::var_os("OTW_INPUT").is_some(),
    };
    // Lent to a program this one started, it comes back when that ends.
    pending || shared.gui.script_lent || !shared.gui.input.is_empty()
}

/// What a thread that waits for its messages does after a round of the
/// wait with nothing to do (`idle_round`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleRound {
    /// Waits on.
    Wait,
    /// Idle long enough: WM_QUIT is posted to it, and the wait ends.
    Quit,
    /// Idle long enough once more, after it took WM_QUIT twice without
    /// ending (a Qt window with unsaved changes refuses to close): the
    /// process ends, as GetMessage's and WaitMessage's idle exit do.
    End,
}

/// `OTW_IDLE_EXIT=n`: the headless runner ends a program whose message
/// loop sat idle `n` rounds (read once per process).
pub fn idle_limit(gui: &mut GuiState) -> Option<u32> {
    *gui.idle_limit.get_or_insert_with(|| std::env::var("OTW_IDLE_EXIT").ok().and_then(|v| v.parse::<u32>().ok()))
}

/// Whether a round of `thread`'s wait counts towards the headless idle
/// exit (`idle_round`) when nothing came during it: an endless wait for
/// messages only (no handles: a wait for an object waits for something),
/// by a thread of a 64-bit program with a window shown, nothing left of
/// the script, and nothing else of the program running meanwhile (the
/// caller looks at that). A 64-bit Qt program waits so in
/// MsgWaitForMultipleObjectsEx once idle, never in GetMessage, and ran on
/// after the script for good (#412). Programs without a window (Firefox's
/// background agent, helpers) and 32-bit ones, whose script is not fed
/// in that wait either, are not ended there.
pub fn idle_wait_counts(ctx: &ApiContext, memory: &dyn GuestMemory, thread: u32, endless: bool, handles: usize) -> bool {
    if !endless || handles != 0 || memory.has_host() || memory.is_worker() {
        return false;
    }
    {
        let shared = ctx.shared.borrow();
        if !shared.x64 || shared.helper || shared.gui.script_lent {
            return false;
        }
    }
    if interactive(ctx, memory) {
        ctx.shared.borrow_mut().gui.wait_idle_rounds = 0;
        return false;
    }
    let shared = ctx.shared.borrow();
    shows_window(&shared.gui, thread)
}

/// Whether `thread` has a top-level window shown.
fn shows_window(gui: &GuiState, thread: u32) -> bool {
    gui.windows.iter().any(|w| w.thread == thread && w.parent == 0 && w.visible)
}

/// One more idle round of `thread`'s wait for its messages (`limit`:
/// `idle_limit`). The rounds add up across waits until input comes
/// (`take_input`): the program's own timers end each wait now and then
/// (NotepadNext's caret, every 500 ms) without it doing anything for
/// anyone (#412).
pub fn idle_round(gui: &mut GuiState, thread: u32, limit: Option<u32>) -> IdleRound {
    let Some(limit) = limit else {
        return IdleRound::Wait;
    };
    gui.wait_idle_rounds += 1;
    if gui.wait_idle_rounds < limit {
        return IdleRound::Wait;
    }
    gui.wait_idle_rounds = 0;
    gui.idle_exits += 1;
    if gui.idle_exits >= 3 {
        return IdleRound::End;
    }
    // As PostQuitMessage(0) from the thread itself.
    gui.quit = true;
    gui.quit_thread = thread;
    gui.quit_code = 0;
    IdleRound::Quit
}

/// Deliver all pending WM_PAINT messages synchronously.
pub fn flush_paints(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    for _ in 0..64 {
        let target = next_paint(&mut ctx.shared.borrow_mut(), 0, memory.current_thread());
        let Some(target) = target else {
            break;
        };
        dispatch_message(
            ctx,
            memory,
            GuestMessage {
                hwnd: target,
                message: WM_PAINT,
                wparam: 0,
                lparam: 0,
            },
        );
    }
}

fn track_caption_button(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    which: i32,
) -> bool {
    let rect_of = |ctx: &ApiContext| {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(hwnd)?;
        let (close, max, min) = caption_buttons(window);
        let rect = match which {
            HTCLOSE => close,
            HTMAXBUTTON => max,
            _ => min,
        }?;
        let (wx, wy) = window_screen_origin(&shared.gui, hwnd);
        Some((rect, rect.offset(wx, wy)))
    };
    let Some((local, screen)) = rect_of(ctx) else {
        return false;
    };
    let draw = |ctx: &ApiContext, pressed: bool| {
        let mut shared = ctx.shared.borrow_mut();
        let maximized = shared
            .gui
            .window(hwnd)
            .map(|w| w.maximized)
            .unwrap_or(false);
        with_painter(&mut shared, hwnd, false, |p| {
            let glyph = match which {
                HTCLOSE => 0,
                HTMAXBUTTON => {
                    if maximized {
                        3
                    } else {
                        1
                    }
                }
                _ => 2,
            };
            crate::win32::theme::caption_button(p, local, glyph, true, pressed);
        });
    };
    draw(ctx, true);
    let mut inside = true;
    if !interactive(ctx, memory) {
        draw(ctx, false);
        return true;
    }
    while let Some(event) = next_raw_input_held(ctx, memory) {
        match event {
            RawInput::Move { x, y } => {
                let now = screen.contains(x, y);
                if now != inside {
                    inside = now;
                    draw(ctx, inside);
                }
            }
            RawInput::Button {
                x,
                y,
                button: 0,
                down: false,
            } => {
                draw(ctx, false);
                return screen.contains(x, y);
            }
            _ => {}
        }
    }
    draw(ctx, false);
    false
}

/// Modal move/size loop started from a caption or border press.
/// Whether a screen point is on a top-level window's caption or icon.
fn is_caption_point(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> bool {
    let shared = ctx.shared.borrow();
    let Some(window) = shared.gui.window(hwnd) else {
        return false;
    };
    if window.style & WS_CHILD != 0 {
        return false;
    }
    let (wx, wy) = window_screen_origin(&shared.gui, hwnd);
    matches!(nc_hit_test(window, x - wx, y - wy), HTCAPTION | HTSYSMENU)
}

/// How far an arrow key moves the window or its edge in the keyboard's
/// Move and Size: 11 pixels, as Windows Server 2022 and 2025 moved it at
/// 1024 x 768 (#994, scripts/windows-oracle/user940.c `994`, run
/// 50504955567: 100 to 111, 122, 133).
const KEY_MOVE_STEP: i32 = 11;

/// WM_SIZING's wParam (WMSZ_LEFT 1 to WMSZ_BOTTOMRIGHT 8) for the frame
/// part a sizing loop moves (HTLEFT to HTBOTTOMRIGHT).
fn sizing_edge(hit: i32) -> u32 {
    (hit - HTLEFT + 1).clamp(1, 8) as u32
}

/// WM_MOVING (`edge` None) or WM_SIZING (the WMSZ edge) with the
/// rectangle the window is to have, in screen coordinates: what the
/// window's procedure left there, which the loop goes on with (#994).
fn ask_moving_rect(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, edge: Option<u32>, rect: Rect) -> Rect {
    let at = scratch(ctx, 16);
    if at == 0 {
        return rect;
    }
    let _ = crate::win32::gdi::write_rect(memory, at, rect);
    match edge {
        Some(edge) => send(ctx, memory, hwnd, WM_SIZING, edge, at),
        None => send(ctx, memory, hwnd, WM_MOVING, 0, at),
    };
    let left = crate::win32::gdi::read_rect(memory, at).unwrap_or(rect);
    free_scratch(ctx, at);
    left
}

/// A move/size loop's way of placing the window, as Windows does it
/// (#994, user940.c `994`, run 50504955567): after WM_SYSCOMMAND (and,
/// for a caption dragged, WM_CAPTURECHANGED) WM_GETMINMAXINFO, for a
/// move too, then WM_ENTERSIZEMOVE; for each step WM_MOVING or WM_SIZING
/// with the rectangle the window is to have, which the window may
/// change; with SPI_GETDRAGFULLWINDOWS the window placed there at once
/// (SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER) when it differs
/// from where the window is; at the end WM_CAPTURECHANGED (lParam 0),
/// the window placed where the loop left it (where it began, cancelled
/// or refused by a WH_CBT hook) whether or not it moved, and
/// WM_EXITSIZEMOVE.
struct MoveSize {
    hwnd: u32,
    start: Rect,
    /// Where the window is, or would be without the outline drag.
    current: Rect,
    outline: bool,
    moving: bool,
    /// Without SPI_GETDRAGFULLWINDOWS: the rectangle whose outline is on
    /// the screen (`drag_outline`), and how far the window's rectangle
    /// is from the screen's origin.
    drawn: Option<Rect>,
    origin: (i32, i32),
    /// How far inside the window's rectangle its frame shows (left, top,
    /// right, bottom: `shown_bounds`, #896).
    shown: (i32, i32, i32, i32),
}

/// The bands of the outline the move/size loop draws for a window at
/// `rect` (screen pixels) without SPI_GETDRAGFULLWINDOWS: its edge,
/// SM_CXFRAME (4) wide, inverted. As Windows Server 2025 and 2022 draw
/// it (#1011, scripts/windows-oracle/probe999.c `outline`, run
/// 50509892105, `testdata/probe999-outline-windows.txt`): every pixel
/// of the bands XORed with white, no pattern, four wide each side, at
/// the window's edge as shown (its frame's, 7 inside the window's
/// rectangle at the left, right and bottom: `shown_bounds`, #896). Top
/// and bottom across, the sides between them, so no pixel is inverted
/// twice.
fn drag_outline(rect: Rect) -> [Rect; 4] {
    let width = SIZE_FRAME.min(rect.width() / 2).min(rect.height() / 2).max(0);
    [
        Rect::new(rect.left, rect.top, rect.right, rect.top + width),
        Rect::new(rect.left, rect.bottom - width, rect.right, rect.bottom),
        Rect::new(rect.left, rect.top + width, rect.left + width, rect.bottom - width),
        Rect::new(rect.right - width, rect.top + width, rect.right, rect.bottom - width),
    ]
}

impl MoveSize {
    fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, start: Rect, moving: bool) -> (Self, (i32, i32), (i32, i32)) {
        let (min, max) = sizing_track(ctx, memory, hwnd);
        send(ctx, memory, hwnd, WM_ENTERSIZEMOVE, 0, 0);
        let (outline, origin, shown) = {
            let shared = ctx.shared.borrow();
            let (sx, sy) = window_screen_origin(&shared.gui, hwnd);
            let shown = shared.gui.window(hwnd).map_or((0, 0, 0, 0), |w| {
                let rect = shown_bounds(w);
                (rect.left, rect.top, w.width - rect.right, w.height - rect.bottom)
            });
            (shared.gui.drag_outline, (sx - start.left, sy - start.top), shown)
        };
        (MoveSize { hwnd, start, current: start, outline, moving, drawn: None, origin, shown }, min, max)
    }

    /// Invert the outline of `rect` on the screen: drawn, or taken off
    /// when it is there.
    fn invert(&self, ctx: &ApiContext, rect: Rect) {
        let (l, t, r, b) = self.shown;
        let rect = Rect::new(rect.left + l, rect.top + t, rect.right - r, rect.bottom - b);
        let bands = drag_outline(rect.offset(self.origin.0, self.origin.1));
        crate::win32::gdi::invert_on_screen(&mut ctx.shared.borrow_mut(), &bands);
    }

    /// One step: `rect` offered to the window (WM_MOVING, or WM_SIZING
    /// with `edge`); what it left. Without SPI_GETDRAGFULLWINDOWS the
    /// outline moves there (#1011): none until the rectangle first
    /// differs from where the window is, then taken off where it was and
    /// drawn anew each time it changes (Windows, probe999.c `outline`).
    fn step(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, edge: Option<u32>, rect: Rect) -> Rect {
        let left = ask_moving_rect(ctx, memory, self.hwnd, if self.moving { None } else { edge }, rect);
        if !self.outline && left != self.current {
            set_window_pos(ctx, memory, self.hwnd, 0, left.left, left.top, left.width(), left.height(), 0x4 | 0x10 | 0x200);
            flush_paints(ctx, memory);
        }
        if self.outline && left != self.drawn.unwrap_or(self.start) {
            if let Some(drawn) = self.drawn {
                self.invert(ctx, drawn);
            }
            self.invert(ctx, left);
            self.drawn = Some(left);
        }
        self.current = left;
        left
    }

    /// The end: the outline taken off, then the window placed at `rect`,
    /// or where it began if a WH_CBT hook refuses (HCBT_MOVESIZE, #801).
    fn end(mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, rect: Rect) {
        if let Some(drawn) = self.drawn.take() {
            self.invert(ctx, drawn);
        }
        loop_lost_capture(ctx, memory, self.hwnd);
        let rect = if crate::win32::inputhook::move_size_refused(ctx, memory, self.hwnd, rect) { self.start } else { rect };
        // (SWP_NOSIZE too for a move that followed the pointer.)
        let flags = 0x4 | 0x200 | u32::from(self.moving && !self.outline);
        set_window_pos(ctx, memory, self.hwnd, 0, rect.left, rect.top, rect.width(), rect.height(), flags);
        flush_paints(ctx, memory);
        send(ctx, memory, self.hwnd, WM_EXITSIZEMOVE, 0, 0);
    }
}

/// The window menu's Move and Size: arrow keys (or the mouse) move the
/// window or its bottom-right corner; Enter or a click accepts, Escape
/// cancels. Each key moves the pointer and then says where it is, so
/// the window hears two WM_MOVING or WM_SIZING for it (#994): a move
/// goes on from where the window left the last one; a size from where
/// the loop began, the window's answers aside.
fn keyboard_move_size(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    size: bool,
) {
    let Some((start, maximized, child, sizable)) = ({
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map(|w| {
            (
                Rect::sized(w.x, w.y, w.width, w.height),
                w.maximized,
                w.style & WS_CHILD != 0,
                w.style & WS_THICKFRAME != 0,
            )
        })
    }) else {
        return;
    };
    // (Not while a window has the mouse: Windows' SC_MOVE then does
    // nothing at all, #940, run 50496517569.)
    if maximized || child || (size && !sizable) || ctx.shared.borrow().gui.capture != 0 || !interactive(ctx, memory) {
        return;
    }
    // (Sizing: held between its track sizes, #954; the first arrow
    // picks the edge that moves, as on Windows, where Left and then
    // Right moves the left edge. Unpicked, the bottom right corner.)
    let (mut loop_, min, max) = MoveSize::begin(ctx, memory, hwnd, start, !size);
    let mut anchor: Option<(i32, i32)> = None;
    let mut edges: (Option<i32>, Option<i32>) = (None, None);
    let mut moved_by = (0, 0);
    let held = |edges: (Option<i32>, Option<i32>), (dx, dy): (i32, i32)| {
        let hit = match edges {
            (Some(HTLEFT), Some(HTTOP)) => HTTOPLEFT,
            (Some(HTLEFT), Some(_)) => HTBOTTOMLEFT,
            (Some(HTLEFT), None) => HTLEFT,
            (Some(_), Some(HTTOP)) => HTTOPRIGHT,
            (Some(_), Some(_)) | (None, None) => HTBOTTOMRIGHT,
            (Some(_), None) => HTRIGHT,
            (None, Some(edge)) => edge,
        };
        (hit, crate::win32::cursor::resized_held(start, hit, dx, dy, min, max))
    };
    let mut cancelled = false;
    while let Some(event) = next_raw_input(ctx, memory) {
        // The message filter hooks first (MSGF_SIZE, #802).
        if crate::win32::inputhook::filter_raw(ctx, memory, crate::win32::inputhook::MSGF_SIZE, hwnd, &event) {
            continue;
        }
        match event {
            RawInput::Key { vk, down: true, .. } => match vk {
                0x25..=0x28 => {
                    let (dx, dy) = match vk {
                        0x25 => (-KEY_MOVE_STEP, 0),
                        0x26 => (0, -KEY_MOVE_STEP),
                        0x27 => (KEY_MOVE_STEP, 0),
                        _ => (0, KEY_MOVE_STEP),
                    };
                    if size {
                        let picked = if dx != 0 { &mut edges.0 } else { &mut edges.1 };
                        if picked.is_none() {
                            *picked = Some(match vk {
                                0x25 => HTLEFT,
                                0x26 => HTTOP,
                                0x27 => HTRIGHT,
                                _ => HTBOTTOM,
                            });
                        } else {
                            moved_by = (moved_by.0 + dx, moved_by.1 + dy);
                            // (No further than the edge can go: a key that
                            // moves it no more is not counted.)
                            let (_, next) = held(edges, moved_by);
                            if next == held(edges, (moved_by.0 - dx, moved_by.1 - dy)).1 {
                                moved_by = (moved_by.0 - dx, moved_by.1 - dy);
                            }
                        }
                        let (hit, rect) = held(edges, moved_by);
                        for _ in 0..2 {
                            loop_.step(ctx, memory, Some(sizing_edge(hit)), rect);
                        }
                    } else {
                        let rect = loop_.current.offset(dx, dy);
                        let left = loop_.step(ctx, memory, None, rect);
                        loop_.step(ctx, memory, None, left);
                    }
                }
                0x0D => break,
                0x1B => {
                    cancelled = true;
                    break;
                }
                _ => {}
            },
            RawInput::Move { x, y } => {
                let (ax, ay) = *anchor.get_or_insert((x, y));
                if size {
                    let (hit, rect) = held(edges, (x - ax, y - ay));
                    if rect != loop_.current {
                        loop_.step(ctx, memory, Some(sizing_edge(hit)), rect);
                    }
                } else {
                    let rect = start.offset(x - ax, y - ay);
                    if rect != loop_.current {
                        loop_.step(ctx, memory, None, rect);
                    }
                }
            }
            RawInput::Button { down: true, .. } => break,
            _ => {}
        }
    }
    let rect = if cancelled { start } else { loop_.current };
    loop_.end(ctx, memory, rect);
}

/// A window's move/size loop (a press on its caption or frame) followed
/// with the button held; Escape puts it back. Its input goes past the
/// thread's message filter hooks (MSGF_SIZE, #802), and its end past the
/// WH_CBT ones (HCBT_MOVESIZE, the new rectangle: a refusal puts the
/// window back, #801). Its messages are `MoveSize`'s: a move goes on
/// from where the window left the last step, by as far as the pointer
/// moved since (a window that keeps WM_MOVING's top at 150 stays there,
/// and then follows the pointer from there, #994); a size from where
/// the loop began, held between the window's track sizes.
pub(crate) fn move_size_loop(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    hit: i32,
    sx: i32,
    sy: i32,
) {
    let Some((start, maximized, child)) = ({
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map(|w| {
            (
                Rect::sized(w.x, w.y, w.width, w.height),
                w.maximized,
                w.style & WS_CHILD != 0,
            )
        })
    }) else {
        return;
    };
    if maximized || child || !interactive(ctx, memory) {
        return;
    }
    // (A press on the caption first says the window lost the mouse,
    // #940: Windows looks for a drag before it moves the window.)
    if hit == HTCAPTION {
        loop_lost_capture(ctx, memory, hwnd);
    }
    let moving = hit == HTCAPTION;
    let (mut loop_, min, max) = MoveSize::begin(ctx, memory, hwnd, start, moving);
    let (screen_w, screen_h) = ctx.shared.borrow().gui.screen;
    // Where a move goes on from (its last step, unless the window
    // changed it), and where the pointer was then.
    let mut base = start;
    let mut last = (sx, sy);
    let mut cancelled = false;
    while let Some(event) = next_raw_input_held(ctx, memory) {
        if crate::win32::inputhook::filter_raw(ctx, memory, crate::win32::inputhook::MSGF_SIZE, hwnd, &event) {
            continue;
        }
        match event {
            RawInput::Move { x, y } => {
                if moving {
                    let free = base.offset(x - last.0, y - last.1);
                    last = (x, y);
                    // Keep the caption reachable.
                    let held = Rect::sized(free.left.clamp(-free.width() + 40, screen_w - 40), free.top.clamp(0, (screen_h - TASKBAR_HEIGHT - 20).max(0)), free.width(), free.height());
                    let left = loop_.step(ctx, memory, None, held);
                    base = if left == held { free } else { left };
                } else {
                    // (Between its track sizes, #925, #954.)
                    let rect = crate::win32::cursor::resized_held(start, hit, x - sx, y - sy, min, max);
                    loop_.step(ctx, memory, Some(sizing_edge(hit)), rect);
                }
            }
            RawInput::Button {
                button: 0,
                down: false,
                ..
            } => break,
            RawInput::Key {
                vk: 0x1B,
                down: true,
                ..
            } => {
                cancelled = true;
                break;
            }
            _ => {}
        }
    }
    let rect = if cancelled { start } else { loop_.current };
    loop_.end(ctx, memory, rect);
}

/// The end of a move/size loop: the window hears WM_CAPTURECHANGED
/// (lParam 0), though GetCapture said no window had the mouse
/// meanwhile, as on Windows (#940, run 50496517569 of
/// scripts/windows-oracle/user940.c: before the last WM_WINDOWPOSCHANGING
/// and WM_EXITSIZEMOVE).
fn loop_lost_capture(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if ctx.shared.borrow().gui.capture == hwnd {
        ctx.shared.borrow_mut().gui.capture = 0;
    }
    send(ctx, memory, hwnd, WM_CAPTURECHANGED, 0, 0);
}

/// Track a press on a window's standard scroll bar. Its input goes past
/// the thread's message filter hooks first (MSGF_SCROLLBAR, #802).
fn scroll_track(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    vertical: bool,
    sx: i32,
    sy: i32,
) {
    let geometry = |ctx: &ApiContext| {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(hwnd)?.clone();
        let (wx, wy) = window_screen_origin(&shared.gui, hwnd);
        // (The vertical one at a mirrored window's left, #811.)
        let (column, row, _) = rtl::scroll_bar_rects(&window, scroll_style(&window));
        let rect = if vertical { column } else { row }?.offset(wx, wy);
        Some((rect, window.scroll[vertical as usize], !vertical && rtl::mirrored(&window), window.scroll_disabled[vertical as usize]))
    };
    let Some((rect, (min, max, pos, page), reversed, disabled)) = geometry(ctx) else {
        return;
    };
    let message = if vertical { WM_VSCROLL } else { WM_HSCROLL };
    let length = if vertical {
        rect.height()
    } else {
        rect.width()
    };
    // (A mirrored window's horizontal bar runs from its right, #821.)
    let along = if vertical {
        sy - rect.top
    } else {
        rtl::along_bar(reversed, rect.left, rect.right, sx)
    };
    let arrow = SCROLL_SIZE.min(length / 2);
    let thumb = scroll_thumb(length, min, max, pos, page);
    // (An arrow EnableScrollBar disabled scrolls nothing, and a bar with
    // both disabled nothing at all, #859.)
    if disabled == ESB_DISABLE_BOTH || (along < arrow && disabled & 1 != 0) || (along >= length - arrow && disabled & 2 != 0) {
        return;
    }
    let code = if along < arrow {
        0 // SB_LINEUP
    } else if along >= length - arrow {
        1 // SB_LINEDOWN
    } else if let Some((start, size)) = thumb {
        if along < start {
            2
        } else if along >= start + size {
            3
        } else {
            5 // SB_THUMBTRACK
        }
    } else {
        return;
    };
    // The window has the mouse while its bar is held: let go, it hears
    // WM_CAPTURECHANGED before SB_ENDSCROLL (#940, run 50496517569).
    set_capture(ctx, memory, hwnd);
    if code != 5 {
        send(ctx, memory, hwnd, message, code, 0);
        let mut last = ctx.shared.borrow().ticks();
        let mut delay = 350;
        if interactive(ctx, memory) {
            loop {
                let now = ctx.shared.borrow().ticks();
                if now - last >= delay {
                    send(ctx, memory, hwnd, message, code, 0);
                    last = now;
                    delay = 50;
                    flush_paints(ctx, memory);
                }
                crate::win32::llhook::release(ctx, memory);
                let event = take_input(ctx);
                // The message filter's: gone.
                if event.as_ref().is_some_and(|taken| crate::win32::inputhook::filter_raw(ctx, memory, crate::win32::inputhook::MSGF_SCROLLBAR, hwnd, taken)) {
                    continue;
                }
                match event {
                    Some(RawInput::Button {
                        button: 0,
                        down: false,
                        ..
                    }) => break,
                    Some(RawInput::Move { x, y }) => ctx.shared.borrow_mut().gui.cursor = (x, y),
                    Some(_) => {}
                    // Released, the release taken by another thread.
                    None if left_button_up(&ctx.shared.borrow().gui) => break,
                    None => {
                        if memory.stopping() {
                            return;
                        }
                        flush_paints(ctx, memory);
                        memory.pump(true);
                    }
                }
            }
        }
        release_held_capture(ctx, memory, hwnd);
        send(ctx, memory, hwnd, message, 8, 0); // SB_ENDSCROLL
        return;
    }
    let (start, size) = thumb.unwrap();
    let grab = along - start;
    let mut current = pos;
    // The press itself says SB_THUMBTRACK with the thumb's place, before
    // the pointer moves (#926: "[the left button goes down]", then
    // "WM_HSCROLL code 5, the message's position 0; the bar's pos 0,
    // track pos 0"; Windows Server 2022 and 2025, run 50468784227).
    set_scroll_track(ctx, hwnd, vertical, Some(pos));
    send(ctx, memory, hwnd, message, make_long(5, pos), 0);
    flush_paints(ctx, memory);
    while let Some(event) = next_raw_input_held(ctx, memory) {
        if crate::win32::inputhook::filter_raw(ctx, memory, crate::win32::inputhook::MSGF_SCROLLBAR, hwnd, &event) {
            continue;
        }
        match event {
            RawInput::Move { x, y } => {
                let along = if vertical {
                    y - rect.top
                } else {
                    rtl::along_bar(reversed, rect.left, rect.right, x)
                };
                let track = length - 2 * arrow - size;
                let offset = (along - grab - arrow).clamp(0, track.max(0));
                let span =
                    (max - min + 1 - page.max(1) as i32 + if page == 0 { 0 } else { 1 }).max(1);
                let value = min
                    + if track > 0 {
                        (offset as i64 * span as i64 / track as i64) as i32
                    } else {
                        0
                    };
                if value != current {
                    current = value;
                    set_scroll_track(ctx, hwnd, vertical, Some(value));
                    send(ctx, memory, hwnd, message, make_long(5, value), 0);
                    flush_paints(ctx, memory);
                }
            }
            RawInput::Button {
                button: 0,
                down: false,
                ..
            } => break,
            _ => {}
        }
    }
    release_held_capture(ctx, memory, hwnd);
    set_scroll_track(ctx, hwnd, vertical, Some(current));
    send(ctx, memory, hwnd, message, make_long(4, current), 0);
    set_scroll_track(ctx, hwnd, vertical, None);
    send(ctx, memory, hwnd, message, 8, 0);
}

/// ReleaseCapture, if `hwnd` still has the mouse.
pub fn release_held_capture(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if ctx.shared.borrow().gui.capture == hwnd {
        set_capture(ctx, memory, 0);
    }
}

fn set_scroll_track(ctx: &ApiContext, hwnd: u32, vertical: bool, value: Option<i32>) {
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.scroll_track[vertical as usize] = value;
    }
}

/// GetScrollInfo's nTrackPos of a window's own bar (0 the horizontal one,
/// 1 the vertical): where its thumb is dragged to, else its position
/// (#898: Windows Server 2022 and 2025, run 50468784227: while the thumb
/// is dragged the position stays what the window last set and nTrackPos
/// goes with the pointer, as WM_xSCROLL's high word does; otherwise the
/// two are the same).
pub fn scroll_track_pos(ctx: &ApiContext, hwnd: u32, bar: usize) -> i32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.scroll_track[bar & 1].unwrap_or(w.scroll[bar & 1].2))
}

// ── Resources ────────────────────────────────────────────────────────────

fn mem_u16(memory: &mut dyn GuestMemory, va: u32) -> Option<u16> {
    let bytes = memory.read_bytes(va, 2)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// Locate a PE32 module's resource directory in guest memory.
pub fn resource_directory(memory: &mut dyn GuestMemory, module: u32) -> Option<u32> {
    let pe_offset = memory.read_u32(module.wrapping_add(0x3c))?;
    let pe = module.wrapping_add(pe_offset);
    if memory.read_bytes(pe, 4)? != *b"PE\0\0" {
        return None;
    }
    let optional = pe.wrapping_add(24);
    // PE32 or PE32+ (whose data directories start 16 bytes later).
    let table = match mem_u16(memory, optional)? {
        0x10b => optional.wrapping_add(96),
        0x20b => optional.wrapping_add(112),
        _ => return None,
    };
    let directories = memory.read_u32(table.wrapping_sub(4))?;
    if directories <= 2 {
        return None;
    }
    let rva = memory.read_u32(table.wrapping_add(2 * 8))?;
    if rva == 0 {
        return None;
    }
    Some(module.wrapping_add(rva))
}

/// A resource name or type: integer id or (upper-cased) string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResName {
    Id(u32),
    Name(String),
}

pub fn res_name(memory: &mut dyn GuestMemory, va: u32) -> ResName {
    if va < 0x10000 {
        return ResName::Id(va);
    }
    let text = read_cstr(memory, va);
    if text.first() == Some(&b'#') {
        if let Ok(id) = String::from_utf8_lossy(&text[1..]).parse::<u32>() {
            return ResName::Id(id);
        }
    }
    ResName::Name(String::from_utf8_lossy(&text).to_ascii_uppercase())
}

/// `res_name` of a W function's name (UTF-16): an ID (`MAKEINTRESOURCE`
/// or "#123") or a name.
pub fn res_name_wide(memory: &mut dyn GuestMemory, va: u32) -> ResName {
    if va < 0x10000 {
        return ResName::Id(va);
    }
    let text = String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va));
    if let Some(id) = text.strip_prefix('#').and_then(|digits| digits.parse::<u32>().ok()) {
        return ResName::Id(id);
    }
    ResName::Name(text.to_uppercase())
}

/// Find a resource: returns (data VA, size).
pub fn find_resource(
    memory: &mut dyn GuestMemory,
    module: u32,
    kind: &ResName,
    name: &ResName,
) -> Option<(u32, u32)> {
    let root = resource_directory(memory, module)?;
    let mut directory = root;
    for (level, wanted) in [Some(kind), Some(name), None].into_iter().enumerate() {
        let named = mem_u16(memory, directory + 12)? as u32;
        let ids = mem_u16(memory, directory + 14)? as u32;
        let mut found = None;
        let mut first = None;
        for index in 0..named + ids {
            let entry = directory + 16 + index * 8;
            let id = memory.read_u32(entry)?;
            let value = memory.read_u32(entry + 4)?;
            if first.is_none() {
                first = Some(value);
            }
            let matches = match wanted {
                None => true,
                Some(ResName::Id(wanted)) => id & 0x8000_0000 == 0 && id == *wanted,
                Some(ResName::Name(wanted)) => {
                    if id & 0x8000_0000 == 0 {
                        false
                    } else {
                        let string = root + (id & 0x7FFF_FFFF);
                        let length = mem_u16(memory, string)? as usize;
                        let bytes = memory.read_bytes(string + 2, length * 2)?;
                        let text: String = bytes
                            .chunks_exact(2)
                            .map(|c| {
                                char::from_u32(u16::from_le_bytes([c[0], c[1]]) as u32)
                                    .unwrap_or('?')
                            })
                            .collect();
                        text.to_ascii_uppercase() == *wanted
                    }
                }
            };
            if matches {
                found = Some(value);
                break;
            }
        }
        let value = if level == 2 { found.or(first)? } else { found? };
        if value & 0x8000_0000 != 0 {
            directory = root + (value & 0x7FFF_FFFF);
        } else {
            let data = root + value;
            let rva = memory.read_u32(data)?;
            let size = memory.read_u32(data + 4)?;
            return Some((module + rva, size));
        }
    }
    None
}

/// Find a resource in `module`, or in any loaded module when `module` is 0.
pub fn find_resource_any(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    module: u32,
    kind: &ResName,
    name: &ResName,
) -> Option<(u32, u32)> {
    if module != 0 {
        if let Some(found) = find_resource(memory, module, kind, name) {
            return Some(found);
        }
    }
    let candidates: Vec<u32> = std::iter::once(ctx.image_base)
        .chain(ctx.modules.borrow().iter().map(|m| m.image_base))
        .collect();
    for candidate in candidates {
        if candidate == module {
            continue;
        }
        if let Some(found) = find_resource(memory, candidate, kind, name) {
            return Some(found);
        }
    }
    None
}

/// Read one ANSI string from a module's RT_STRING table.
pub fn resource_string(
    memory: &mut dyn GuestMemory,
    module: u32,
    id: u32,
) -> Option<Vec<u8>> {
    resource_string_units(memory, module, id).map(|units| crate::win32::unicode::wide_to_ansi(&units))
}

/// A string table entry as the resource holds it, UTF-16 (a property
/// sheet page's PSP_USETITLE id, #732); None when absent or empty.
pub fn resource_string_units(memory: &mut dyn GuestMemory, module: u32, id: u32) -> Option<Vec<u16>> {
    resource_string_entry(memory, module, id).map(|(_, units)| units).filter(|units| !units.is_empty())
}

/// A string table entry: the address of its text in the resource (what
/// LoadStringW with no buffer length gives, #767) and the text, UTF-16;
/// an empty entry of a block that is there is its address and no text.
/// None when the block is absent or cut short.
pub fn resource_string_entry(memory: &mut dyn GuestMemory, module: u32, id: u32) -> Option<(u32, Vec<u16>)> {
    let (va, size) = find_resource(memory, module, &ResName::Id(6), &ResName::Id(id / 16 + 1))?;
    let bytes = memory.read_bytes(va, size.min(0x1_0000) as usize)?;
    let (offset, units) = string_table_entry(&bytes, (id % 16) as usize)?;
    Some((va + offset as u32, units))
}

/// Entry `index` (0-15) of an RT_STRING block: the byte offset of its text
/// and the text. Each entry is its length in UTF-16 units, then that many
/// units, no terminating NUL.
fn string_table_entry(bytes: &[u8], index: usize) -> Option<(usize, Vec<u16>)> {
    let mut offset = 0usize;
    for current in 0..=index {
        let units = u16::from_le_bytes([*bytes.get(offset)?, *bytes.get(offset + 1)?]) as usize;
        offset += 2;
        let end = offset.checked_add(units * 2)?;
        if end > bytes.len() {
            return None;
        }
        if current == index {
            return Some((offset, bytes[offset..end].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()));
        }
        offset = end;
    }
    None
}

/// The string table entry LoadString reads: in `instance` (the calling
/// module's for NULL), else the first module with it.
fn load_string_entry(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, id: u32, caller: u32) -> Option<(u32, Vec<u16>)> {
    let module = if instance != 0 {
        instance
    } else {
        ctx.modules
            .borrow()
            .iter()
            .find(|m| caller >= m.image_base && caller < m.image_base.wrapping_add(m.size))
            .map(|m| m.image_base)
            .unwrap_or(ctx.image_base)
    };
    let own = resource_string_entry(memory, module, id);
    if own.as_ref().is_some_and(|(_, units)| !units.is_empty()) {
        return own;
    }
    for candidate in ctx.modules.borrow().iter().map(|m| m.image_base).collect::<Vec<_>>() {
        if let Some(found) = resource_string_entry(memory, candidate, id).filter(|(_, units)| !units.is_empty()) {
            return Some(found);
        }
    }
    own
}

/// LoadStringW (#767): the entry's UTF-16 whole, cut to the buffer and
/// NUL-terminated, its length in units returned; with a buffer length of
/// 0, a pointer to the read-only text in the resource (not terminated)
/// stored in the buffer and the entry's full length returned.
pub fn load_string_w(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], caller: u32) -> u32 {
    let (instance, id, buffer, capacity) = (args[0], args[1], args[2], args[3]);
    if buffer == 0 {
        return 0;
    }
    let entry = load_string_entry(ctx, memory, instance, id, caller);
    if capacity == 0 {
        let Some((va, units)) = entry else { return 0 };
        let _ = memory.write_ptr(buffer, u64::from(va));
        return units.len() as u32;
    }
    let units = entry.map(|(_, units)| units).unwrap_or_default();
    let copied = units.len().min(capacity as usize - 1);
    crate::win32::unicode::write_wide(memory, buffer, &units[..copied], true);
    copied as u32
}

/// Load a bitmap resource as a GDI bitmap handle.
/// `LoadIconA`: a handle whose images come from the module's icon
/// resources, or the system icons for a null instance. A handle is returned
/// even when no image is found, as programs rarely check.
pub fn load_icon(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name_va: u32,
) -> u32 {
    let images = if instance == 0 {
        crate::win32::icon::system_icon(name_va)
    } else {
        let name = res_name(memory, name_va);
        icon_resource(ctx, memory, instance, &name)
    };
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.alloc_handle() | 0x0050_0000;
    if let Some(images) = images {
        shared.gui.icons.insert(handle, images);
    }
    handle
}

/// An icon handle with the resource's image closest to `size` pixels
/// (both of its images that size), as LoadIconWithScaleDown and
/// LoadImage with a size give: 0 when there is no such icon.
pub fn load_icon_sized(ctx: &ApiContext, memory: &mut dyn GuestMemory, instance: u32, name_va: u32, size: i32) -> u32 {
    if instance == 0 || size <= 0 {
        return load_icon(ctx, memory, instance, name_va);
    }
    let name = res_name(memory, name_va);
    let Some(image) = crate::win32::icon::load(ctx, memory, instance, &name, size) else {
        return 0;
    };
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.alloc_handle() | 0x0050_0000;
    shared.gui.icons.insert(handle, crate::win32::icon::Icon { large: image.clone(), small: image });
    handle
}

/// The large and small images of the icon resource `name` of a module.
fn icon_resource(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name: &ResName,
) -> Option<crate::win32::icon::Icon> {
    let large = crate::win32::icon::load(ctx, memory, instance, name, 32);
    let small = crate::win32::icon::load(ctx, memory, instance, name, 16);
    large
        .zip(small)
        .map(|(large, small)| crate::win32::icon::Icon { large, small })
}

/// A handle to the icon resource `name` of a module, if it has one.
pub fn load_icon_named(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name: &ResName,
) -> Option<u32> {
    let images = icon_resource(ctx, memory, instance, name)?;
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.alloc_handle() | 0x0050_0000;
    shared.gui.icons.insert(handle, images);
    Some(handle)
}

pub fn load_bitmap(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name_va: u32,
) -> u32 {
    let name = res_name(memory, name_va);
    load_bitmap_named(ctx, memory, instance, &name)
}

/// A handle to the bitmap resource `name` of a module (0 when it has none).
pub fn load_bitmap_named(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    instance: u32,
    name: &ResName,
) -> u32 {
    if instance == 0 {
        return 0;
    }
    let Some((va, _size)) = find_resource_any(ctx, memory, instance, &ResName::Id(2), name) else {
        return 0;
    };
    let Some(surface) = gdi::surface_from_dib(memory, va, None) else {
        return 0;
    };
    ctx.shared
        .borrow_mut()
        .gdi
        .insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface, dib: None }))
}

/// `LoadImage(IMAGE_BITMAP, LR_LOADFROMFILE)`: the bitmap in the `.bmp`
/// file at `path_va`, scaled to `width` x `height` when they are not 0.
pub fn load_bitmap_file(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    path_va: u32,
    width: i32,
    height: i32,
) -> u32 {
    let path = crate::win32::crt::read_path(ctx, memory, path_va);
    let Some(bytes) = crate::win32::crt::host_path_in(ctx, &path).and_then(|p| std::fs::read(p).ok())
    else {
        return 0;
    };
    let Some(mut surface) = gdi::surface_from_bmp_file(&bytes) else {
        return 0;
    };
    if width > 0 || height > 0 {
        let w = if width > 0 { width } else { surface.width };
        let h = if height > 0 { height } else { surface.height };
        // (The program's cx and cy: a picture larger than a surface may
        // be is NULL, as Windows fails it, #350.)
        if !crate::win32::gfx::surface_fits(w, h) {
            ctx.shared.borrow_mut().last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
            return 0;
        }
        surface = gdi::scaled_surface(&surface, w, h);
    }
    ctx.shared
        .borrow_mut()
        .gdi
        .insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface, dib: None }))
}

// ── API surface ──────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    if let Some(count) = crate::win32::nt6::display::modes_arg_count(name) {
        return Some(count);
    }
    if crate::win32::menu::arg_count(name).is_some() {
        return crate::win32::menu::arg_count(name);
    }
    if crate::win32::controls::arg_count(name).is_some() {
        return crate::win32::controls::arg_count(name);
    }
    if crate::win32::clipboard::arg_count(name).is_some() {
        return crate::win32::clipboard::arg_count(name);
    }
    Some(match name {
        "GetFocus"
        | "GetActiveWindow"
        | "GetForegroundWindow"
        | "GetShellWindow"
        | "GetCapture"
        | "ReleaseCapture"
        | "GetDesktopWindow"
        | "GetMessagePos"
        | "GetMessageTime"
        | "InSendMessage"
        | "WaitMessage"
        | "GetCursor"
        | "GetDoubleClickTime"
        | "DestroyCaret"
        | "GetKBCodePage" => 0,
        "SetProcessDefaultLayout" | "GetProcessDefaultLayout" => 1,
        "GetMessageA" => 4,
        "PeekMessageA" | "MsgWaitForMultipleObjects" => 5,
        "CreateWindowExA" => 12,
        "TabbedTextOutA" => 8,
        "GetWindowRgn" | "GetWindowRgnBox" => 2,
        "SetWindowRgn" => 3,
        "DrawTextA" | "SetRect" | "GetTabbedTextExtentA" => 5,
        "DrawTextExA" | "LoadImageA" => 6,
        "MessageBoxA" | "SendMessageA" | "PostMessageA" | "WinHelpA" | "PostThreadMessageA"
        | "CallMsgFilterA" | "SetWindowsHookExA" | "CallNextHookEx" | "SetTimer"
        | "RedrawWindow" | "UnpackDDElParam" | "ReuseDDElParam" => {
            if name == "RedrawWindow" || name == "UnpackDDElParam" {
                4
            } else if name == "ReuseDDElParam" {
                5
            } else if name == "CallMsgFilterA" {
                2
            } else {
                4
            }
        }
        "DefWindowProcA" | "DefMDIChildProcA" | "DefDlgProcA" => 4,
        "OTW_ButtonProc" | "OTW_EditProc" | "OTW_StaticProc" | "OTW_ListBoxProc"
        | "OTW_ComboBoxProc" | "OTW_ScrollBarProc" | "OTW_MDIClientProc" | "OTW_MenuProc"
        | "OTW_ColorPanelProc" | "OTW_RichEditProc" | "OTW_ConsoleProc" | "OTW_OleClipboardProc" => 4,
        "DefFrameProcA" | "CallWindowProcA" => 5,
        "RegisterClassA" | "RegisterClassExA" => 1,
        "UnregisterClassA" => 2,
        "GetClassNameA" | "GetWindowTextA" | "GetClassInfoA" | "GetClassInfoExA" => 3,
        "SetWindowLongA"
        | "InvalidateRect"
        | "ChildWindowFromPoint"
        | "RealChildWindowFromPoint"
        | "ValidateRect"
        | "GetUpdateRect"
        | "ScrollWindowEx" => {
            if name == "ValidateRect" {
                2
            } else if name == "ScrollWindowEx" {
                8
            } else {
                3
            }
        }
        "MoveWindow" => 6,
        // (hwnd, POINT by value).
        "DragDetect" => 3,
        "SetWindowPos" => 7,
        "ScrollWindow" => 5,
        "LoadStringA" | "LoadStringW" => 4,
        "GetSystemMetrics"
        | "UpdateWindow"
        | "GetDC"
        | "GetDlgCtrlID"
        | "GetCursorPos"
        | "GetCursorInfo"
        | "PostQuitMessage"
        | "IsIconic"
        | "IsZoomed"
        | "DestroyWindow"
        | "MessageBeep"
        | "GetLastActivePopup"
        | "SetFocus"
        | "SetForegroundWindow"
        | "AllowSetForegroundWindow"
        | "LockSetForegroundWindow"
        | "FlashWindowEx"
        | "SetActiveWindow"
        | "DispatchMessageA"
        | "TranslateMessage"
        | "GetParent"
        | "IsWindow"
        | "IsWindowEnabled"
        | "IsWindowVisible"
        | "GetWindowDC"
        | "GetSysColor"
        | "SetCapture"
        | "BringWindowToTop"
        | "GetWindowTextLengthA"
        | "UnhookWindowsHookEx"
        | "SetMessageQueue"
        | "ReplyMessage"
        | "GetKeyState"
        | "GetAsyncKeyState"
        | "DestroyCursor"
        | "DestroyIcon"
        | "RegisterClipboardFormatA"
        | "CharUpperA"
        | "CharLowerA"
        | "LockWindowUpdate"
        | "GetCaretPos"
        | "ClipCursor"
        | "CharNextA"
        | "RegisterWindowMessageA"
        | "GetTopWindow"
        | "IsRectEmpty"
        | "SetRectEmpty"
        | "GetSysColorBrush"
        | "ShowCaret"
        | "HideCaret"
        | "SetCursor"
        | "GetKeyboardState" => 1,
        "GetWindowLongA"
        | "GetClientRect"
        | "GetWindowRect"
        | "ShowWindow"
        | "EnableWindow"
        | "ReleaseDC"
        | "ScreenToClient"
        | "ClientToScreen"
        | "WindowFromPoint"
        | "GetWindow"
        | "IsChild"
        | "SetParent"
        | "CharPrevA"
        | "LoadCursorA"
        | "LoadIconA"
        | "LoadBitmapA"
        | "GetPropA"
        | "RemovePropA"
        | "SetCursorPos"
        | "CopyRect"
        | "EqualRect"
        | "OemToCharA"
        | "CharToOemA"
        | "CharLowerBuffA"
        | "CharUpperBuffA"
        | "GetWindowPlacement"
        | "SetWindowPlacement"
        | "ShowOwnedPopups"
        | "GetWindowThreadProcessId"
        | "KillTimer"
        | "SetWindowTextA"
        | "FlashWindow"
        | "SetCaretPos" => 2,
        "SetPropA" | "GetDCEx" | "FillRect" | "FrameRect" | "InflateRect" | "IntersectRect"
        | "OffsetRect" | "PtInRect" | "UnionRect" | "SubtractRect" | "DrawFocusRect"
        | "InvertRect" | "wvsprintfA" | "DrawIcon" | "MapWindowPoints" | "CreateCaret"
        | "DrawEdge" => match name {
            "DrawFocusRect" | "InvertRect" => 2,
            "DrawIcon" | "PtInRect" | "OffsetRect" | "InflateRect" | "SetPropA" | "GetDCEx"
            | "FillRect" | "FrameRect" | "IntersectRect" | "UnionRect" | "SubtractRect"
            | "wvsprintfA" => 3,
            "MapWindowPoints" | "CreateCaret" | "DrawEdge" => 4,
            _ => 3,
        },
        "GrayStringA" => 9,
        // (buffer, format, ...): cdecl, so as many values as a format
        // may use are read (the caller pops them).
        "wsprintfA" => 2 + WSPRINTF_VALUES,
        "SystemParametersInfoA" => 4,
        "BeginPaint" | "EndPaint" => 2,
        "BeginDeferWindowPos" => 1,
        "DeferWindowPos" => 8,
        "EndDeferWindowPos" => 1,
        "ShowScrollBar" | "EnableScrollBar" | "GetScrollPos" | "SetScrollPos"
        | "GetScrollRange" | "SetScrollRange" | "SetScrollInfo" | "GetScrollInfo" => match name {
            "GetScrollPos" => 2,
            "ShowScrollBar" | "EnableScrollBar" | "GetScrollInfo" => 3,
            "SetScrollPos" | "GetScrollRange" | "SetScrollInfo" => 4,
            _ => 5,
        },
        "AdjustWindowRect" => 3,
        "AdjustWindowRectEx" => 4,
        "TranslateMDISysAccel" => 2,
        "CopyAcceleratorTableA" => 3,
        "EnumWindows" | "EnumChildWindows" | "EnumThreadWindows" => {
            if name == "EnumWindows" {
                2
            } else {
                3
            }
        }
        "FindWindowA" => 2,
        "CreateIconIndirect" | "CreateIcon" => {
            if name == "CreateIcon" {
                7
            } else {
                1
            }
        }
        "CreateCursor" => 7,
        "LoadCursorFromFileA" => 1,
        _ => return None,
    })
}

/// The images of the cursors and icons the program made, by handle.
#[derive(Default)]
struct CursorImages(std::collections::HashMap<u32, std::sync::Arc<crate::win32::cursor::PointerImage>>);

/// The image of cursor `handle` the program made, if it has one.
pub fn cursor_image(ctx: &ApiContext, handle: u32) -> Option<std::sync::Arc<crate::win32::cursor::PointerImage>> {
    ctx.shared.borrow_mut().ext.get_mut::<CursorImages>().0.get(&handle).cloned()
}

/// Keep `image` as the program's cursor `handle`'s: SetCursor (and a
/// class cursor over its window) shows it (#709).
pub fn remember_cursor_image(ctx: &ApiContext, handle: u32, image: crate::win32::cursor::PointerImage) {
    ctx.shared.borrow_mut().ext.get_mut::<CursorImages>().0.insert(handle, std::sync::Arc::new(image));
}

/// A new cursor handle with `image` (None: an image OTW could not read,
/// shown as the arrow).
fn new_cursor(ctx: &ApiContext, image: Option<crate::win32::cursor::PointerImage>) -> u32 {
    let handle = ctx.shared.borrow_mut().alloc_handle() | 0x0050_0000;
    if let Some(image) = image {
        remember_cursor_image(ctx, handle, image);
    }
    handle
}

/// The image of cursor resource `name` of module `instance` (#709):
/// its `RT_GROUP_CURSOR`'s image for a 32-pixel cursor, an `RT_CURSOR`
/// of its hot spot (two WORDs) and a DIB.
fn cursor_resource_image(memory: &mut dyn GuestMemory, instance: u32, name: &ResName) -> Option<crate::win32::cursor::PointerImage> {
    let (group_va, group_size) = find_resource(memory, instance, &ResName::Id(12), name)?;
    let group = memory.read_bytes(group_va, group_size.min(4096) as usize)?;
    let id = crate::win32::cursor::pick_cursor(&group, 32)?;
    let (va, size) = find_resource(memory, instance, &ResName::Id(1), &ResName::Id(id))?;
    let data = memory.read_bytes(va, size.min(0x40_0000) as usize)?;
    let hot = (u16::from_le_bytes([*data.first()?, *data.get(1)?]) as i32, u16::from_le_bytes([*data.get(2)?, *data.get(3)?]) as i32);
    crate::win32::cursor::PointerImage::from_cursor_dib(data.get(4..)?, hot)
}

/// LoadCursorFromFile, LoadImage(IMAGE_CURSOR, LR_LOADFROMFILE): a
/// `.cur` or `.ani` file's cursor (an animated one's first frame); 0 when
/// there is no such file or it is not a cursor (#709).
fn load_cursor_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, path_va: u32) -> u32 {
    let path = read_cstr(memory, path_va);
    let bytes = crate::win32::crt::host_path_in(ctx, &path).and_then(|p| std::fs::read(p).ok());
    let Some(bytes) = bytes else {
        ctx.shared.borrow_mut().last_error = 2; // ERROR_FILE_NOT_FOUND
        return 0;
    };
    match crate::win32::cursor::PointerImage::from_cursor_file(&bytes) {
        Some(image) => new_cursor(ctx, Some(image)),
        None => {
            ctx.shared.borrow_mut().last_error = 13; // ERROR_INVALID_DATA
            0
        }
    }
}

/// The image an ICONINFO at `info` makes (CreateIconIndirect): its
/// colour bitmap (with alpha, or the mask's see-through pixels) or, for a
/// monochrome one, its mask; a cursor's hot spot, an icon's centre.
fn icon_indirect_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u32) -> Option<crate::win32::cursor::PointerImage> {
    // ICONINFO { BOOL fIcon; DWORD xHotspot, yHotspot; HBITMAP hbmMask, hbmColor }.
    let x64 = memory.ptr_size() == 8;
    let icon = memory.read_u32(info)? != 0;
    let hot = (memory.read_u32(info + 4)? as i32, memory.read_u32(info + 8)? as i32);
    let (mask_at, colour_at) = if x64 { (16, 24) } else { (12, 16) };
    let mask = memory.read_ptr(info + mask_at).unwrap_or(0) as u32;
    let colour = memory.read_ptr(info + colour_at).unwrap_or(0) as u32;
    let mask = crate::win32::gdi::bitmap_argb(ctx, memory, mask)?;
    let colour = if colour != 0 { crate::win32::gdi::bitmap_argb(ctx, memory, colour) } else { None };
    let mut image = crate::win32::cursor::PointerImage::from_icon(
        (mask.width, mask.height, &mask.pixels),
        colour.as_ref().map(|c| (c.width, c.height, c.pixels.as_slice(), c.alpha && c.bits_per_pixel == 32)),
        hot,
    )?;
    if icon {
        image.hot = (image.width / 2, image.height / 2);
    }
    Some(image)
}

#[allow(clippy::cognitive_complexity)]
pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
    caller: u32,
) -> Option<ApiOutcome> {
    let outcome = dispatch_call(ctx, memory, name, args, caller);
    // Another process may ask for this one's windows' sizes at any time
    // (Firefox's GPU process sizes a popup's drawing by the popup, #266):
    // a window made, moved, sized, shown or hidden is told at once, not
    // the next time this process looks for messages.
    if outcome.is_some() && name_of(name).is_some_and(changes_geometry) {
        crate::win32::embed::publish(ctx);
    }
    outcome
}

/// Whether a USER32 call can change where a window is, its size or
/// whether it shows.
fn changes_geometry(name: &str) -> bool {
    matches!(
        name,
        "CreateWindowExA"
            | "CreateWindowExW"
            | "DestroyWindow"
            | "ShowWindow"
            | "ShowWindowAsync"
            | "SetWindowPos"
            | "MoveWindow"
            | "EndDeferWindowPos"
            | "SetWindowPlacement"
            | "SetWindowLongA"
            | "SetWindowLongW"
            | "SetWindowLongPtrA"
            | "SetWindowLongPtrW"
            | "SetParent"
    )
}

fn dispatch_call(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
    caller: u32,
) -> Option<ApiOutcome> {
    let name = name_of(name)?;
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    if crate::win32::menu::arg_count(name).is_some() {
        return crate::win32::menu::dispatch(ctx, memory, name, args, count);
    }
    if crate::win32::controls::arg_count(name).is_some() {
        return crate::win32::controls::dispatch(ctx, memory, name, args, count, caller);
    }
    if crate::win32::clipboard::arg_count(name).is_some() {
        return crate::win32::clipboard::dispatch(ctx, memory, name, args, count);
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let a = |i: usize| args[i] as i32;
    // The display's modes: one implementation for 32- and 64-bit programs.
    if crate::win32::nt6::display::modes_arg_count(name).is_some() {
        let wide: Vec<u64> = args.iter().map(|&v| v as u64).collect();
        return crate::win32::nt6::display::modes_api(ctx, memory, name, &wide).and_then(|v| ok(v as u32));
    }
    ensure_builtin_classes(ctx);

    match name {
        "DefWindowProcA" | "DefMDIChildProcA" | "DefDlgProcA" | "OTW_ButtonProc"
        | "OTW_EditProc" | "OTW_StaticProc" | "OTW_ListBoxProc" | "OTW_ComboBoxProc"
        | "OTW_ScrollBarProc" | "OTW_MDIClientProc" | "OTW_MenuProc" | "OTW_ColorPanelProc"
        | "OTW_RichEditProc" | "OTW_ConsoleProc" | "OTW_OleClipboardProc" => {
            ok(builtin_proc(ctx, memory, name, args))
        }
        "DefFrameProcA" => ok(def_window_proc(
            ctx, memory, args[0], args[2], args[3], args[4],
        )),
        "CallWindowProcA" => ok(call_wndproc(
            ctx, memory, args[0], args[1], args[2], args[3], args[4],
        )),

        // ── Classes ──
        "RegisterClassA" | "RegisterClassExA" => {
            // WNDCLASS, or WNDCLASSEX (cbSize first), in the process's layout.
            let (layout, first) = crate::win32::x64::window_class(name == "RegisterClassExA");
            let view = crate::win32::x64::View::new(memory, &layout, args[0]);
            let field = |memory: &mut dyn GuestMemory, index: usize| view.get32(memory, first + index);
            let style = field(memory, 0);
            // A 64-bit program's procedure above 4 GiB is kept as a thunk
            // (#280).
            let wndproc = view.get_code(ctx, memory, first + 1);
            let cls_extra = field(memory, 2);
            let wnd_extra = field(memory, 3);
            let instance = field(memory, 4);
            let icon = field(memory, 5);
            let cursor = field(memory, 6);
            let background = field(memory, 7);
            let menu_name = field(memory, 8);
            let class_va = field(memory, 9);
            // WNDCLASSEX's hIconSm (#875).
            let icon_small = if name == "RegisterClassExA" { field(memory, 10) } else { 0 };
            let class_name = class_name_from(ctx, memory, class_va);
            let mut shared = ctx.shared.borrow_mut();
            if let Some(existing) = shared
                .gui
                .classes
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&class_name))
            {
                // Re-registering a built-in class name is allowed for apps
                // that supersede it; others fail with ERROR_CLASS_ALREADY_EXISTS.
                if existing.instance != 0 || existing.wndproc == wndproc {
                    shared.last_error = 1410;
                    return ok(0);
                }
            }
            shared
                .gui
                .classes
                .retain(|c| !c.name.eq_ignore_ascii_case(&class_name));
            let atom = 0xC100 + shared.gui.classes.len() as u32 + shared.gui.atoms.len() as u32;
            shared.gui.classes.push(GuestClass {
                name: class_name,
                wndproc,
                style,
                cls_extra,
                wnd_extra,
                instance,
                icon,
                icon_small,
                cursor,
                background,
                menu_name,
                atom,
                // (Windows refuses more than a few hundred; a bogus count
                // does not make a huge class.)
                extra: vec![0; cls_extra.min(MAX_CLASS_EXTRA) as usize],
            });
            ok(atom)
        }
        "UnregisterClassA" => {
            let class_name = class_name_from(ctx, memory, args[0]);
            ctx.shared
                .borrow_mut()
                .gui
                .classes
                .retain(|c| !c.name.eq_ignore_ascii_case(&class_name));
            ok(1)
        }
        "GetClassInfoA" | "GetClassInfoExA" => {
            let class_name = class_name_from(ctx, memory, args[1]);
            let class = ctx
                .shared
                .borrow()
                .gui
                .classes
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&class_name))
                .cloned();
            match class {
                Some(class) => {
                    let (layout, first) = crate::win32::x64::window_class(name == "GetClassInfoExA");
                    let view = crate::win32::x64::View::new(memory, &layout, args[2]);
                    let values = [
                        class.style,
                        class.wndproc,
                        class.cls_extra,
                        class.wnd_extra,
                        if class.instance == 0 {
                            args[0]
                        } else {
                            class.instance
                        },
                        class.icon,
                        class.cursor,
                        class.background,
                        class.menu_name,
                        args[1],
                    ];
                    for (index, value) in values.iter().enumerate() {
                        view.set(memory, first + index, *value);
                    }
                    if name == "GetClassInfoExA" {
                        view.set(memory, first + 10, class.small_icon());
                    }
                    // The procedure as the program gave it (#280).
                    view.set_code(ctx, memory, first + 1, class.wndproc);
                    ok(1)
                }
                None => {
                    ctx.shared.borrow_mut().last_error = 1411;
                    ok(0)
                }
            }
        }
        "GetClassNameA" => {
            let class = ctx
                .shared
                .borrow()
                .gui
                .window(args[0])
                .map(|w| w.class.as_bytes().to_vec())
                .unwrap_or_default();
            let mut class = class;
            class.truncate(args[2].saturating_sub(1) as usize);
            let _ = write_cstr(memory, args[1], &class);
            ok(class.len() as u32)
        }

        // ── Window lifecycle ──
        "CreateWindowExA" => {
            // (Called by CreateWindowExW: a Unicode window, #675.)
            let wide = std::mem::take(&mut ctx.shared.borrow_mut().gui.creating_wide);
            let class = class_name_from(ctx, memory, args[1]);
            let title = if args[2] >= 0x10000 {
                read_cstr(memory, args[2])
            } else {
                Vec::new()
            };
            let params = CreateParams {
                ex_style: args[0],
                class,
                class_va: args[1],
                title,
                title_va: args[2],
                style: args[3],
                x: a(4),
                y: a(5),
                width: a(6),
                height: a(7),
                parent: args[8],
                menu: args[9],
                instance: args[10],
                param: args[11],
                wide,
                title_wide: None,
            };
            ok(create_window(ctx, memory, params))
        }
        "DestroyWindow" => {
            // A WH_CBT hook may keep it (HCBT_DESTROYWND, #793).
            if is_window(ctx, args[0]) && cbt_refuses(ctx, memory, HCBT_DESTROYWND, args[0], 0) {
                return ok(0);
            }
            // No such window (its thread ended, #856; destroyed before).
            if names_no_window(ctx, args[0]) {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                return ok(0);
            }
            ok(destroy_window(ctx, memory, args[0]) as u32)
        }
        "ShowWindow" => ok(show_window(ctx, memory, args[0], args[1]) as u32),
        "IsWindow" => ok((is_window(ctx, args[0]) || window_owner(ctx, args[0]).0 != 0) as u32),
        "IsWindowVisible" => {
            if let Some(geometry) = foreign_geometry(ctx, args[0]) {
                return ok(geometry.visible as u32);
            }
            ok(is_visible_chain(&ctx.shared.borrow().gui, args[0]) as u32)
        }
        "IsWindowEnabled" => ok(ctx
            .shared
            .borrow()
            .gui
            .window(args[0])
            .map(|w| !w.disabled)
            .unwrap_or(false) as u32),
        "IsIconic" => ok(ctx
            .shared
            .borrow()
            .gui
            .window(args[0])
            .map(|w| w.minimized)
            .unwrap_or(false) as u32),
        "IsZoomed" => ok(ctx
            .shared
            .borrow()
            .gui
            .window(args[0])
            .map(|w| w.maximized)
            .unwrap_or(false) as u32),
        "EnableWindow" => ok(enable_window(ctx, memory, args[0], args[1] != 0) as u32),
        "SetWindowTextA" => {
            let result = send(ctx, memory, args[0], WM_SETTEXT, 0, args[1]);
            ok(result.max(1))
        }
        "GetWindowTextA" => {
            if args[2] == 0 {
                return ok(0);
            }
            ok(send(ctx, memory, args[0], WM_GETTEXT, args[2], args[1]))
        }
        "GetWindowTextLengthA" => ok(send(ctx, memory, args[0], WM_GETTEXTLENGTH, 0, 0)),
        "GetParent" => {
            let shared = ctx.shared.borrow();
            ok(shared
                .gui
                .window(args[0])
                .map(|w| {
                    if desktop_child(w) {
                        DESKTOP_HWND
                    } else if w.style & WS_CHILD != 0 {
                        w.parent
                    } else {
                        w.owner
                    }
                })
                .unwrap_or(0))
        }
        "SetParent" => {
            // Another process's window made a child of one of ours (the
            // compositor window of Firefox's GPU process, #206): what it
            // draws shows in ours from now on.
            if crate::win32::xmsg::other_process(ctx, args[0]).is_some() {
                let parent = args[1];
                let ours = parent != 0 && parent != DESKTOP_HWND && is_window(ctx, parent);
                crate::win32::embed::set_host(args[0], if ours { parent } else { 0 });
                crate::win32::embed::publish(ctx);
                return ok(DESKTOP_HWND);
            }
            let mut shared = ctx.shared.borrow_mut();
            let Some(window) = shared.gui.window_mut(args[0]) else {
                return ok(0);
            };
            let previous = window.parent;
            window.parent = args[1];
            invalidate_all(&mut shared.gui, args[0]);
            ok(previous)
        }
        "IsChild" => ok(is_descendant(&ctx.shared.borrow().gui, args[1], args[0]) as u32),
        "GetDesktopWindow" => ok(DESKTOP_HWND),
        "GetTopWindow" => {
            let shared = ctx.shared.borrow();
            if args[0] == 0 || args[0] == DESKTOP_HWND {
                ok(shared
                    .gui
                    .windows
                    .iter()
                    .rev()
                    .find(|w| w.style & WS_CHILD == 0 && w.visible)
                    .map(|w| w.hwnd)
                    .unwrap_or(0))
            } else {
                ok(children(&shared.gui, args[0]).last().copied().unwrap_or(0))
            }
        }
        "GetWindow" => {
            let shared = ctx.shared.borrow();
            let gui = &shared.gui;
            let Some(window) = gui.window(args[0]) else {
                return ok(0);
            };
            let siblings: Vec<u32> = if window.style & WS_CHILD != 0 {
                children(gui, window.parent)
            } else {
                gui.windows
                    .iter()
                    .filter(|w| w.style & WS_CHILD == 0)
                    .map(|w| w.hwnd)
                    .collect()
            };
            let position = siblings.iter().position(|h| *h == args[0]);
            ok(match args[1] {
                0 => siblings.last().copied().unwrap_or(0),
                1 => siblings.first().copied().unwrap_or(0),
                2 => position
                    .and_then(|p| p.checked_sub(1))
                    .map(|p| siblings[p])
                    .unwrap_or(0),
                3 => position
                    .and_then(|p| siblings.get(p + 1))
                    .copied()
                    .unwrap_or(0),
                4 if desktop_child(window) => 0,
                4 => window.owner,
                5 => children(gui, args[0]).last().copied().unwrap_or(0),
                _ => 0,
            })
        }
        "GetLastActivePopup" => {
            let shared = ctx.shared.borrow();
            ok(shared
                .gui
                .windows
                .iter()
                .rev()
                .find(|w| {
                    w.owner == args[0]
                        && w.visible
                        && w.style & WS_CHILD == 0
                        && !desktop_child(w)
                        && w.class != "#32768"
                })
                .map(|w| w.hwnd)
                .unwrap_or(args[0]))
        }
        // GetWindowThreadProcessId(window, &process): the thread that made
        // it; another process's window names that process.
        "GetWindowThreadProcessId" => {
            let (pid, thread) = window_owner(ctx, args[0]);
            if args[1] != 0 && pid != 0 {
                let _ = memory.write_u32(args[1], pid);
            }
            if pid == 0 {
                ctx.shared.borrow_mut().last_error = crate::win32::xmsg::ERROR_INVALID_WINDOW_HANDLE;
            }
            ok(thread)
        }
        "EnumWindows" | "EnumChildWindows" | "EnumThreadWindows" => {
            // A thread that ended or never was (#873): TRUE, no window,
            // ERROR_INVALID_PARAMETER.
            if name == "EnumThreadWindows" && no_such_thread(ctx, args[0], memory.current_thread()) {
                ctx.shared.borrow_mut().last_error = 87;
                return ok(1);
            }
            let asked = if args[0] == 0 { memory.current_thread() } else { args[0] };
            let (proc_va, lparam, list) = {
                let shared = ctx.shared.borrow();
                match name {
                    "EnumChildWindows" => {
                        let mut all = Vec::new();
                        fn walk(gui: &GuiState, hwnd: u32, out: &mut Vec<u32>) {
                            for child in children(gui, hwnd).into_iter().rev() {
                                out.push(child);
                                walk(gui, child, out);
                            }
                        }
                        walk(&shared.gui, args[0], &mut all);
                        (args[1], args[2], all)
                    }
                    // (The thread's own top-level windows, #873; another
                    // process's thread has none here.)
                    "EnumThreadWindows" => (
                        args[1],
                        args[2],
                        shared
                            .gui
                            .windows
                            .iter()
                            .rev()
                            .filter(|w| w.style & WS_CHILD == 0 && (w.thread == 0 || w.thread == asked) && crate::win32::tid::process_of(asked).is_none_or(|pid| pid == shared.pid))
                            .map(|w| w.hwnd)
                            .collect(),
                    ),
                    _ => (
                        args[0],
                        args[1],
                        shared
                            .gui
                            .windows
                            .iter()
                            .rev()
                            .filter(|w| w.style & WS_CHILD == 0)
                            .map(|w| w.hwnd)
                            .collect(),
                    ),
                }
            };
            // A 64-bit program's lParam whole (#283).
            let lparam = crate::win32::x64::whole(ctx, lparam);
            for hwnd in list {
                if memory.call_guest_wide(proc_va, &[u64::from(hwnd), lparam]).unwrap_or(0) as u32 == 0 {
                    break;
                }
            }
            ok(1)
        }
        "FindWindowA" => {
            let class = if args[0] != 0 {
                Some(class_name_from(ctx, memory, args[0]))
            } else {
                None
            };
            let title = if args[1] != 0 {
                Some(crate::win32::unicode::ansi_to_string(&read_cstr(memory, args[1])))
            } else {
                None
            };
            ok(find_any_window(ctx, 0, 0, class.as_deref(), title.as_deref()))
        }

        // ── Window data ──
        "GetWindowLongA" => {
            let shared = ctx.shared.borrow();
            let Some(window) = shared.gui.window(args[0]) else {
                return ok(0);
            };
            let index = a(1);
            ok(match index {
                -4 => window.wndproc,
                -6 => window.instance,
                -8 => {
                    if desktop_child(window) {
                        0
                    } else if window.style & WS_CHILD != 0 {
                        window.parent
                    } else {
                        window.owner
                    }
                }
                -12 => window.id,
                -16 => reported_style(window),
                -20 => reported_ex_style(window),
                -21 => window.user_data as u32,
                i if i >= 0 => {
                    let i = i as usize;
                    if i + 4 <= window.extra.len() {
                        u32::from_le_bytes([
                            window.extra[i],
                            window.extra[i + 1],
                            window.extra[i + 2],
                            window.extra[i + 3],
                        ])
                    } else {
                        0
                    }
                }
                _ => 0,
            })
        }
        "SetWindowLongA" => {
            let index = a(1);
            let value = args[2];
            // GWL_STYLE and GWL_EXSTYLE: WM_STYLECHANGING and
            // WM_STYLECHANGED around the change (#634).
            if index == -16 || index == -20 {
                return ok(set_style(ctx, memory, args[0], index, value).unwrap_or(0));
            }
            let mut shared = ctx.shared.borrow_mut();
            let x64 = shared.x64;
            let Some(window) = shared.gui.window_mut(args[0]) else {
                return ok(0);
            };
            let previous = match index {
                -4 => std::mem::replace(&mut window.wndproc, value),
                -6 => std::mem::replace(&mut window.instance, value),
                -8 => std::mem::replace(&mut window.owner, value),
                -12 => std::mem::replace(&mut window.id, value),
                -21 => std::mem::replace(&mut window.user_data, u64::from(value)) as u32,
                i if i >= 0 => {
                    let i = i as usize;
                    if i + 4 <= window.extra.len() {
                        let previous = u32::from_le_bytes([
                            window.extra[i],
                            window.extra[i + 1],
                            window.extra[i + 2],
                            window.extra[i + 3],
                        ]);
                        window.extra[i..i + 4].copy_from_slice(&value.to_le_bytes());
                        // DWL_DLGPROC: 4 in a 32-bit process (a 64-bit
                        // one's DWLP_DLGPROC is 8, `x64::set_window_long_ptr`).
                        if i == 4 && window.class == "#32770" && !x64 {
                            window.dlg_proc = value;
                        }
                        previous
                    } else {
                        0
                    }
                }
                _ => 0,
            };
            ok(previous)
        }
        "GetPropA" | "RemovePropA" => {
            let key = prop_key(ctx, memory, args[1]);
            let mut shared = ctx.shared.borrow_mut();
            let Some(window) = shared.gui.window_mut(args[0]) else {
                return ok(0);
            };
            let value = window
                .props
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| *v)
                .unwrap_or(0);
            // A 64-bit program's value that does not fit 32 bits, whole.
            let whole = window.wide_props.iter().find(|(k, v)| *k == key && *v as u32 == value).map(|(_, v)| *v);
            if name == "RemovePropA" {
                window.props.retain(|(k, _)| *k != key);
                window.wide_props.retain(|(k, _)| *k != key);
            }
            drop(shared);
            ok(match whole {
                Some(whole) => crate::win32::x64::give_back(ctx, whole),
                None => value,
            })
        }
        "SetPropA" => {
            let key = prop_key(ctx, memory, args[1]);
            let mut shared = ctx.shared.borrow_mut();
            let Some(window) = shared.gui.window_mut(args[0]) else {
                return ok(0);
            };
            window.props.retain(|(k, _)| *k != key);
            window.wide_props.retain(|(k, _)| *k != key);
            drop(shared);
            let whole = crate::win32::x64::whole(ctx, args[2]);
            let mut shared = ctx.shared.borrow_mut();
            let Some(window) = shared.gui.window_mut(args[0]) else {
                return ok(0);
            };
            if whole != u64::from(args[2]) {
                window.wide_props.push((key.clone(), whole));
            }
            window.props.push((key, args[2]));
            ok(1)
        }
        "GetDlgCtrlID" => ok(ctx
            .shared
            .borrow()
            .gui
            .window(args[0])
            .map(|w| w.id)
            .unwrap_or(0)),

        // ── Geometry ──
        "GetClientRect" => {
            // Another process's window (Firefox's GPU process sizes its
            // drawing by the browser window, #206).
            let foreign = foreign_geometry(ctx, args[0]);
            if std::env::var_os("OTW_TRACE_EMBED").is_some() && crate::win32::xmsg::other_process(ctx, args[0]).is_some() {
                eprintln!("[embed] process {:#x}: GetClientRect of another process's window {:#x}: {foreign:?}", ctx.shared.borrow().pid, args[0]);
            }
            if let Some(geometry) = foreign {
                let _ = write_rect(memory, args[1], Rect::new(0, 0, geometry.client.0, geometry.client.1));
                return ok(1);
            }
            let size = if args[0] == DESKTOP_HWND || args[0] == 0 {
                Some(ctx.shared.borrow().gui.screen)
            } else {
                ctx.shared.borrow().gui.window(args[0]).map(client_size)
            };
            let Some((w, h)) = size else {
                return ok(0);
            };
            let _ = write_rect(memory, args[1], Rect::new(0, 0, w, h));
            ok(1)
        }
        // SetWindowRgn(window, region, redraw): the window takes the
        // region's shape (window coordinates); the system owns the region
        // from then on and deletes it (as Wine does at once: the window
        // keeps a copy). A null region gives the window its rectangle back.
        "SetWindowRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            if shared.gui.window(args[0]).is_none() {
                return ok(0);
            }
            let region = if args[1] == 0 {
                None
            } else {
                match shared.gdi.objects.get(&args[1]) {
                    Some(crate::win32::gdi::GdiObject::Region(region)) => Some(region.normalized()),
                    _ => return ok(0),
                }
            };
            if args[1] != 0 {
                shared.gdi.objects.remove(&args[1]);
            }
            if let Some(window) = shared.gui.window_mut(args[0]) {
                window.region = region;
            }
            if args[2] != 0 {
                invalidate_all(&mut shared.gui, args[0]);
            }
            shared.gui.mark_dirty();
            ok(1)
        }
        // GetWindowRgn(window, region): a copy of the window region into
        // `region`, and its kind; ERROR (0) when the window has none.
        // GetWindowRgnBox(window, RECT*): its bounding box.
        "GetWindowRgn" | "GetWindowRgnBox" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(region) = shared.gui.window(args[0]).and_then(|w| w.region.clone()) else {
                return ok(0);
            };
            let kind = crate::win32::gdi::region_kind(&region);
            if name == "GetWindowRgnBox" {
                drop(shared);
                return ok(if write_rect(memory, args[1], region.bounds()).is_some() { kind } else { 0 });
            }
            match shared.gdi.objects.get_mut(&args[1]) {
                Some(crate::win32::gdi::GdiObject::Region(target)) => {
                    *target = region;
                    ok(kind)
                }
                _ => ok(0),
            }
        }
        "GetWindowRect" => {
            if let Some(geometry) = foreign_geometry(ctx, args[0]) {
                let (l, t, r, b) = geometry.rect;
                let _ = write_rect(memory, args[1], Rect::new(l, t, r, b));
                return ok(1);
            }
            if !is_window(ctx, args[0]) {
                return ok(0);
            }
            let rect = window_screen_rect(&ctx.shared.borrow().gui, args[0]);
            let _ = write_rect(memory, args[1], rect);
            ok(1)
        }
        // (A mirrored window's client x grows to the left from its client
        // area's right edge, #811.)
        "ClientToScreen" | "ScreenToClient" => {
            let x = memory.read_u32(args[1]).unwrap_or(0) as i32;
            let y = memory.read_u32(args[1] + 4).unwrap_or(0) as i32;
            let gui = &ctx.shared.borrow().gui;
            let (nx, ny) = if name == "ClientToScreen" {
                rtl::client_to_screen(gui, args[0], x, y)
            } else {
                rtl::screen_to_client(gui, args[0], x, y)
            };
            let _ = memory.write_u32(args[1], nx as u32);
            let _ = memory.write_u32(args[1] + 4, ny as u32);
            ok(1)
        }
        // (Mirrored windows' x times -1, a RECT's left and right swapped,
        // #811.)
        "MapWindowPoints" => {
            let count = args[3].min(4096);
            let mut points: Vec<(i32, i32)> = (0..count)
                .map(|index| {
                    let va = args[2] + index * 8;
                    (memory.read_u32(va).unwrap_or(0) as i32, memory.read_u32(va + 4).unwrap_or(0) as i32)
                })
                .collect();
            let result = rtl::map_points(&ctx.shared.borrow().gui, args[0], args[1], &mut points);
            for (index, (x, y)) in points.into_iter().enumerate() {
                let va = args[2] + index as u32 * 8;
                let _ = memory.write_u32(va, x as u32);
                let _ = memory.write_u32(va + 4, y as u32);
            }
            ok(result)
        }
        "WindowFromPoint" => {
            let shared = ctx.shared.borrow();
            let (x, y) = (a(0), a(1));
            ok(match top_level_at(&shared.gui, x, y) {
                Some(top) => child_at(&shared.gui, top, x, y),
                None => DESKTOP_HWND,
            })
        }
        // RealChildWindowFromPoint skips hidden children and
        // WS_EX_TRANSPARENT ones, as ChildWindowFromPointEx(CWP_SKIPINVISIBLE
        // | CWP_SKIPTRANSPARENT) (Wine's; #729: Notepad++ asks it whether
        // the pointer is on its rebar for a toolbar tip's text).
        "ChildWindowFromPoint" | "RealChildWindowFromPoint" => {
            let flags = if name == "RealChildWindowFromPoint" { CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT } else { 0 };
            ok(child_window_from_point(&ctx.shared.borrow().gui, args[0], a(1), a(2), flags))
        }
        "MoveWindow" => {
            let flags = 0x4 | 0x10 | if args[5] == 0 { 0x8 } else { 0 };
            ok(set_window_pos(ctx, memory, args[0], 0, a(1), a(2), a(3), a(4), flags) as u32)
        }
        "SetWindowPos" => ok(set_window_pos(
            ctx,
            memory,
            args[0],
            args[1],
            a(2),
            a(3),
            a(4),
            a(5),
            args[6],
        ) as u32),
        "BringWindowToTop" => {
            ok(set_window_pos(ctx, memory, args[0], 0, 0, 0, 0, 0, 0x1 | 0x2) as u32)
        }
        "BeginDeferWindowPos" => {
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_handle();
            shared.gui.deferred.insert(handle, Vec::new());
            ok(handle)
        }
        "DeferWindowPos" => {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(list) = shared.gui.deferred.get_mut(&args[0]) {
                list.push([
                    args[1], args[2], args[3], args[4], args[5], args[6], args[7],
                ]);
                ok(args[0])
            } else {
                ok(0)
            }
        }
        "EndDeferWindowPos" => {
            let list = ctx
                .shared
                .borrow_mut()
                .gui
                .deferred
                .remove(&args[0])
                .unwrap_or_default();
            for entry in list {
                set_window_pos(
                    ctx,
                    memory,
                    entry[0],
                    entry[1],
                    entry[2] as i32,
                    entry[3] as i32,
                    entry[4] as i32,
                    entry[5] as i32,
                    entry[6],
                );
            }
            ok(1)
        }
        "GetWindowPlacement" => {
            let shared = ctx.shared.borrow();
            let Some(window) = shared.gui.window(args[0]) else {
                return ok(0);
            };
            let show = if window.minimized {
                2
            } else if window.maximized {
                3
            } else {
                1
            };
            // (A maximized window's normal place is where SW_RESTORE puts
            // it, #996, #954: run 50504955567's "normal 20 20 220 170".)
            let normal = restore_rect(window).filter(|_| window.maximized).unwrap_or(Rect::sized(window.x, window.y, window.width, window.height));
            let values = [
                44u32,
                0,
                show,
                u32::MAX,
                u32::MAX,
                u32::MAX,
                u32::MAX,
                normal.left as u32,
                normal.top as u32,
                normal.right as u32,
                normal.bottom as u32,
            ];
            drop(shared);
            for (index, value) in values.iter().enumerate() {
                let _ = memory.write_u32(args[1] + index as u32 * 4, *value);
            }
            ok(1)
        }
        "SetWindowPlacement" => {
            let show = memory.read_u32(args[1] + 8).unwrap_or(1);
            let hidden = ctx.shared.borrow().gui.window(args[0]).is_some_and(|w| !w.visible);
            if placement_shows_first(hidden, show) {
                show_window(ctx, memory, args[0], show);
            }
            let rect = read_rect(memory, args[1] + 28).unwrap_or_default();
            // USER keeps restored placements on the work area: a rectangle
            // that would be off screen keeps the current position.
            let (sw, sh) = ctx.shared.borrow().gui.screen;
            let work = Rect::new(0, 0, sw, sh - TASKBAR_HEIGHT);
            let current = ctx
                .shared
                .borrow()
                .gui
                .window(args[0])
                .map(|w| Rect::sized(w.x, w.y, w.width, w.height));
            if let Some(current) = current {
                let sane_size = rect.width() > 0
                    && rect.height() > 0
                    && rect.width() <= 4 * sw
                    && rect.height() <= 4 * sh;
                let (width, height) = if sane_size {
                    (rect.width().min(sw), rect.height().min(sh - TASKBAR_HEIGHT))
                } else {
                    (current.width(), current.height())
                };
                let visible =
                    rect.intersect(&work).width() >= 32 && rect.intersect(&work).height() >= 16;
                let (x, y) = if visible && sane_size {
                    (rect.left, rect.top)
                } else {
                    (current.left, current.top)
                };
                let x = x.clamp(work.left, (work.right - width).max(work.left));
                let y = y.clamp(work.top, (work.bottom - height).max(work.top));
                set_window_pos(ctx, memory, args[0], 0, x, y, width, height, 0x4 | 0x10);
            }
            let visible = ctx
                .shared
                .borrow()
                .gui
                .window(args[0])
                .map(|w| w.visible)
                .unwrap_or(false);
            if visible || show != 0 {
                show_window(ctx, memory, args[0], show);
            }
            ok(1)
        }
        "AdjustWindowRect" | "AdjustWindowRectEx" => {
            let Some(rect) = read_rect(memory, args[0]) else {
                return ok(0);
            };
            let ex = if name == "AdjustWindowRectEx" {
                args[3]
            } else {
                0
            };
            let (mut l, mut t, mut r, mut b) =
                nc_insets_for(args[1] & !(WS_VSCROLL | WS_HSCROLL), ex, args[2] != 0);
            if args[1] & WS_CAPTION == WS_CAPTION && ex & (WS_EX_STATICEDGE | WS_EX_CLIENTEDGE) == WS_EX_STATICEDGE {
                // Windows' answer for a caption with a static edge is a
                // pixel short of the window it makes (7, 30, 7, 7 against
                // a client area at 8,31; #896, run 50521084241).
                (l, t, r, b) = (l - 1, t - 1, r - 1, b - 1);
            }
            let _ = write_rect(
                memory,
                args[0],
                Rect::new(rect.left - l, rect.top - t, rect.right + r, rect.bottom + b),
            );
            ok(1)
        }
        "ShowOwnedPopups" => ok(1),
        "LockWindowUpdate" => ok(1),

        // ── Painting ──
        "BeginPaint" => ok(begin_paint(ctx, memory, args[0], args[1])),
        "EndPaint" => {
            let hdc = crate::win32::x64::View::new(memory, &crate::win32::x64::PAINTSTRUCT, args[1]).get32(memory, 0);
            end_paint(ctx, args[0], hdc);
            ok(1)
        }
        "GetDC" | "GetWindowDC" | "GetDCEx" => {
            let window_dc = name == "GetWindowDC" || (name == "GetDCEx" && args[2] & 1 != 0);
            let target = if args[0] == 0 || args[0] == DESKTOP_HWND {
                DcTarget::Screen
            } else if is_window(ctx, args[0]) {
                DcTarget::Window {
                    hwnd: args[0],
                    client: !window_dc,
                    paint: None,
                }
            } else {
                return ok(0);
            };
            // (Mirrored for a WS_EX_LAYOUTRTL window, #805.)
            ok(crate::win32::gdi::mirror::window_dc(&mut ctx.shared.borrow_mut(), target))
        }
        "ReleaseDC" => {
            let mut shared = ctx.shared.borrow_mut();
            shared.gdi.dcs.remove(&args[1]);
            crate::win32::see_through::update_holes(&mut shared, args[0]);
            ok(1)
        }
        "InvalidateRect" => {
            let rect = read_rect(memory, args[1]);
            let mut shared = ctx.shared.borrow_mut();
            if args[0] == 0 {
                let tops: Vec<u32> = shared
                    .gui
                    .windows
                    .iter()
                    .filter(|w| w.style & WS_CHILD == 0)
                    .map(|w| w.hwnd)
                    .collect();
                for top in tops {
                    invalidate_all(&mut shared.gui, top);
                }
            } else {
                let rect = device_rect(&shared.gui, args[0], rect);
                invalidate(&mut shared.gui, args[0], rect, args[2] != 0, false);
            }
            ok(1)
        }
        "ValidateRect" => {
            let mut shared = ctx.shared.borrow_mut();
            let rect = device_rect(&shared.gui, args[0], read_rect(memory, args[1]));
            validate(&mut shared.gui, args[0], rect);
            ok(1)
        }
        "RedrawWindow" => {
            const RDW_INVALIDATE: u32 = 0x1;
            const RDW_ERASE: u32 = 0x4;
            const RDW_VALIDATE: u32 = 0x8;
            const RDW_FRAME: u32 = 0x400;
            const RDW_ALLCHILDREN: u32 = 0x80;
            const RDW_UPDATENOW: u32 = 0x100;
            let flags = args[3];
            let rect = read_rect(memory, args[1]);
            let rect = if args[2] != 0 {
                match ctx.shared.borrow().gdi.objects.get(&args[2]) {
                    Some(gdi::GdiObject::Region(region)) => Some(region.bounds()),
                    _ => rect,
                }
            } else {
                rect
            };
            let hwnd = if args[0] == 0 {
                ctx.shared.borrow().gui.main_hwnd
            } else {
                args[0]
            };
            let rect = device_rect(&ctx.shared.borrow().gui, hwnd, rect);
            {
                let mut shared = ctx.shared.borrow_mut();
                if flags & RDW_INVALIDATE != 0 {
                    invalidate(
                        &mut shared.gui,
                        hwnd,
                        rect,
                        flags & RDW_ERASE != 0,
                        flags & RDW_ALLCHILDREN != 0,
                    );
                }
                if flags & RDW_FRAME != 0 {
                    if let Some(window) = shared.gui.window_mut(hwnd) {
                        window.nc_dirty = true;
                    }
                }
                if flags & RDW_VALIDATE != 0 {
                    validate(&mut shared.gui, hwnd, rect);
                }
            }
            if flags & RDW_UPDATENOW != 0 {
                update_window(ctx, memory, hwnd);
            }
            ok(1)
        }
        "UpdateWindow" => {
            update_window(ctx, memory, args[0]);
            ok(1)
        }
        "GetUpdateRect" => {
            let bounds = ctx
                .shared
                .borrow()
                .gui
                .window(args[0])
                .map(|w| rtl::client_rect_flip(w, w.update.bounds()))
                .unwrap_or_default();
            if args[1] != 0 {
                let _ = write_rect(memory, args[1], bounds);
            }
            if args[2] != 0 && !bounds.is_empty() {
                let erase = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(args[0])
                    .map(|w| w.erase)
                    .unwrap_or(false);
                if erase {
                    let hdc = crate::win32::gdi::mirror::window_dc(&mut ctx.shared.borrow_mut(), DcTarget::Window {
                        hwnd: args[0],
                        client: true,
                        paint: None,
                    });
                    send(ctx, memory, args[0], WM_ERASEBKGND, hdc, 0);
                    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
                    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(args[0]) {
                        w.erase = false;
                    }
                }
            }
            ok((!bounds.is_empty()) as u32)
        }
        "ScrollWindow" | "ScrollWindowEx" => {
            let (hwnd, dx, dy) = (args[0], a(1), a(2));
            let rect = read_rect(memory, args[3]);
            scroll_window(ctx, hwnd, dx, dy, rect);
            ok(1)
        }

        // ── Messages ──
        "GetMessageA" => {
            // (Through GetMessageW: characters as UTF-16, #691.)
            let wide = std::mem::take(&mut ctx.shared.borrow_mut().gui.fetching_wide);
            // On a shared desktop, wait by yielding to the other programs:
            // the call is made again when this program next runs.
            if memory.can_yield() {
                if let Some(message) =
                    fetch_message(ctx, memory, args[1], args[2], args[3], true, false)
                {
                    write_fetched(ctx, memory, args[0], message, wide);
                    get_message_hooks(ctx, memory, args[0], true);
                    return ok((message.message != WM_QUIT) as u32);
                }
                crate::win32::procs::waits(ctx, memory.current_thread());
                if memory.yield_now() {
                    return ok(0);
                }
            }
            // A thread with another under it comes off the CPU while it has
            // nothing (the one under it runs: WiX's Burn has its engine's
            // loop on the first thread, its user interface's on another).
            if let Some(message) = fetch_message(ctx, memory, args[1], args[2], args[3], true, false) {
                write_fetched(ctx, memory, args[0], message, wide);
                get_message_hooks(ctx, memory, args[0], true);
                return ok((message.message != WM_QUIT) as u32);
            }
            if crate::win32::sync::suspend_for_messages(ctx, memory) {
                return ok(1);
            }
            let message = fetch_message(ctx, memory, args[1], args[2], args[3], true, true);
            let message = message.unwrap_or(GuestMessage {
                hwnd: 0,
                message: WM_QUIT,
                wparam: 0,
                lparam: 0,
            });
            write_fetched(ctx, memory, args[0], message, wide);
            get_message_hooks(ctx, memory, args[0], true);
            ok((message.message != WM_QUIT) as u32)
        }
        "PeekMessageA" => {
            let wide = std::mem::take(&mut ctx.shared.borrow_mut().gui.fetching_wide);
            let remove = args[4] & 1 != 0;
            match fetch_message(ctx, memory, args[1], args[2], args[3], remove, false) {
                Some(message) => {
                    write_fetched(ctx, memory, args[0], message, wide);
                    get_message_hooks(ctx, memory, args[0], remove);
                    ok(1)
                }
                None => {
                    // For a window that is not there (destroyed, #445).
                    if args[1] != 0 && args[1] != u32::MAX && !is_window(ctx, args[1]) {
                        ctx.shared.borrow_mut().last_error = crate::win32::xmsg::ERROR_INVALID_WINDOW_HANDLE;
                    }
                    ok(0)
                }
            }
        }
        "WaitMessage" => {
            loop {
                advance_timed_script(ctx, memory);
                crate::win32::xmsg::take(ctx);
                let thread = memory.current_thread();
                let ready = {
                    let mut shared = ctx.shared.borrow_mut();
                    let now = shared.ticks();
                    messages_for(&shared.gui, now, thread)
                        || activation_waits_for(&shared.gui, thread)
                        || deactivation_waits_for(&shared.gui, thread)
                        // Only windows that are shown get painted.
                        || paint_order(&shared.gui).iter().any(|h| {
                            owned_by(&shared.gui, *h, thread)
                                && is_visible_chain(&shared.gui, *h)
                                && shared
                                    .gui
                                    .window(*h)
                                    .map(|w| !w.update.is_empty() || w.nc_dirty)
                                    .unwrap_or(false)
                        })
                        || {
                            let _ = &mut shared;
                            false
                        }
                };
                if ready || memory.stopping() {
                    break;
                }
                // Other threads of the program run while this one waits.
                if crate::win32::sync::run_ready_threads(ctx, memory) {
                    continue;
                }
                // A thread with another under it comes off the CPU until a
                // message comes, as in GetMessage: NSIS's Banner plug-in
                // waits so on a thread of its own while the installer's
                // goes on (Firefox's uninstaller hung with its banner).
                if crate::win32::sync::suspend_for_messages(ctx, memory) {
                    return ok(1);
                }
                if !memory.has_host() {
                    // Headless: wait as GetMessage does (scripted input, idle
                    // exit), then leave the message for the PeekMessage that
                    // follows.
                    if let Some(message) = fetch_message(ctx, memory, 0, 0, 0, true, true) {
                        // A program whose loop ignores the idle WM_QUIT ends
                        // once it has been idle a few times over.
                        if message.message == WM_QUIT && ctx.shared.borrow().gui.idle_exits >= 3 {
                            return Some(ApiOutcome {
                                wide: None,
                                value: 0,
                                arg_count: count,
                                exit_code: Some(0),
                            });
                        }
                        ctx.shared.borrow_mut().gui.posted.push_front(message);
                    }
                    break;
                }
                crate::win32::procs::waits(ctx, thread);
                if memory.yield_now() {
                    return ok(0);
                }
                memory.pump(true);
            }
            let current = memory.current_thread();
            crate::win32::procs::pumped(ctx, memory, current);
            ok(1)
        }
        "MsgWaitForMultipleObjects" => {
            crate::win32::xmsg::take(ctx);
            let messages = {
                let shared = ctx.shared.borrow();
                !shared.gui.queue.is_empty()
                    || !shared.gui.posted.is_empty()
                    || !shared.gui.input.is_empty()
            };
            let current = memory.current_thread();
            crate::win32::procs::pumped(ctx, memory, current);
            if !messages {
                crate::win32::procs::waits(ctx, memory.current_thread());
                if memory.yield_now() {
                    return ok(0);
                }
                memory.pump(true);
            }
            ok(if messages { args[0] } else { 0x0102 })
        }
        "TranslateMessage" => {
            let message = read_message(memory, args[0]);
            if message.message == WM_KEYDOWN || message.message == WM_SYSKEYDOWN {
                let mut shared = ctx.shared.borrow_mut();
                if post_key_chars(&mut shared.gui, message.hwnd, Some(message.lparam)) {
                    return ok(1);
                }
            }
            ok(0)
        }
        "DispatchMessageA" => {
            let message = read_message(memory, args[0]);
            ok(dispatch_message(ctx, memory, message))
        }
        "SendMessageA" => {
            let debug = std::env::var_os("OTW_DEBUG_REBAR").is_some() && matches!(args[1], 0x401 | 0x406 | 0x40A | 0x40B);
            if debug {
                let words: Vec<u32> = (0..20).map(|i| memory.read_u32(args[3] + i * 4).unwrap_or(0)).collect();
                eprintln!("[rebar] msg={:#x} band={} info={:x?}", args[1], args[2], words);
            }
            let result = send(ctx, memory, args[0], args[1], args[2], args[3]);
            if let Ok(target) = std::env::var("OTW_DEBUG_SEND") {
                if u32::from_str_radix(target.trim_start_matches("0x"), 16).ok() == Some(args[0]) {
                    let after: Vec<u32> = (0..4).map(|i| memory.read_u32(args[3].wrapping_add(i * 4)).unwrap_or(0)).collect();
                    eprintln!("[send] {:#x} msg={:#x} w={:#x} l={:#x} -> {:#x} l*={:x?}", args[0], args[1], args[2], args[3], result, after);
                }
            }
            ok(result)
        }
        "PostMessageA" => {
            if is_broadcast(args[0]) {
                // (The last error is left as it was: #871.)
                let tops = broadcast_windows(&ctx.shared.borrow().gui, true);
                for top in tops {
                    post(ctx, top, args[1], args[2], args[3]);
                }
            } else if args[0] != 0 && !is_window(ctx, args[0]) {
                // No such window (destroyed, #445): Windows refuses it.
                ctx.shared.borrow_mut().last_error = crate::win32::xmsg::ERROR_INVALID_WINDOW_HANDLE;
                return ok(0);
            } else {
                post(ctx, args[0], args[1], args[2], args[3]);
            }
            ok(1)
        }
        // To a thread of this process, for its loop alone; to any other,
        // the process's queue.
        "PostThreadMessageA" => {
            // A thread of another process (thread ids are system-wide):
            // into that thread's queue there (`xmsg::take`).
            let me = ctx.shared.borrow().pid;
            // (One that has made no USER call has no queue yet, #879.)
            let other = crate::win32::tid::process_of(args[0]).filter(|&pid| pid != me);
            if other.is_some() && crate::win32::tid::made_no_user_call(args[0]) {
                ctx.shared.borrow_mut().last_error = 1444; // ERROR_INVALID_THREAD_ID
                return ok(0);
            }
            if let Some(pid) = other {
                let message = crate::win32::xmsg::Message { id: 0, high: (0, 0), from: me, thread: args[0], hwnd: 0, message: args[1], wparam: args[2], lparam: args[3], wide: false, kind: crate::win32::xmsg::Kind::Posted, data: None };
                crate::win32::xmsg::deliver_to(pid, message);
                return ok(1);
            }
            // A thread of this process that ended (#856), or an id no
            // thread has (#873): ERROR_INVALID_THREAD_ID.
            if crate::win32::sync::thread_ended(ctx, args[0]) || no_such_thread(ctx, args[0], memory.current_thread()) {
                ctx.shared.borrow_mut().last_error = 1444;
                return ok(0);
            }
            if crate::win32::sync::thread_exists(ctx, args[0]) {
                let message = GuestMessage { hwnd: 0, message: args[1], wparam: args[2], lparam: args[3] };
                ctx.shared.borrow_mut().gui.thread_posted.push_back((args[0], message));
                crate::win32::sync::wake_key(ctx, crate::win32::kobj::KEY_MESSAGES);
            } else {
                post(ctx, 0, args[1], args[2], args[3]);
            }
            ok(1)
        }
        "PostQuitMessage" => {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.quit = true;
            shared.gui.quit_thread = memory.current_thread();
            shared.gui.quit_code = args[0];
            ok(0)
        }
        // (TRUE after ReplyMessage too, as measured on Windows: #847.)
        "InSendMessage" => ok(u32::from(in_send_message_ex(ctx, memory.current_thread()) != 0)),
        // ReplyMessage(result): an LRESULT, a 64-bit program's whole.
        "ReplyMessage" => {
            let result = crate::win32::x64::whole(ctx, args[0]);
            ok(reply_message(ctx, memory, result))
        }
        "SetMessageQueue" => ok(1),
        "GetMessagePos" => {
            let (x, y) = ctx.shared.borrow().gui.message_pos;
            ok(make_long(x, y))
        }
        "GetMessageTime" => ok(ctx.shared.borrow().gui.message_time),
        "SetWindowsHookExA" => {
            if std::env::var_os("OTW_TRACE_HOOKS").is_some() {
                eprintln!("[hook] set {} proc={:#x} thread={}", a(0), args[1], args[3]);
            }
            // (kind, procedure, module, thread id: 0 for all threads)
            if let Some(error) = hook_refused(ctx, a(0), args[1], args[2], args[3], memory.current_thread()) {
                ctx.shared.borrow_mut().last_error = error;
                return ok(0);
            }
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_handle();
            shared.gui.hooks.push(GuestHook {
                handle,
                kind: a(0),
                proc_va: args[1],
                thread: args[3],
                owner: memory.current_thread(),
            });
            // A low-level hook sees the whole desktop's input (#803).
            if matches!(a(0), crate::win32::llhook::WH_KEYBOARD_LL | crate::win32::llhook::WH_MOUSE_LL) && args[1] != 0 {
                let pid = shared.pid;
                drop(shared);
                crate::win32::llhook::register(pid, memory.current_thread(), handle, a(0), crate::win32::llhook::user_timeout());
            }
            ok(handle)
        }
        "UnhookWindowsHookEx" => {
            let mut shared = ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            // A hook for a thread that ended since: refused, the last
            // error left as it was (#856, threadend.c).
            if let Some(index) = gui.dead_hooks.iter().position(|&h| h == args[0]) {
                gui.dead_hooks.swap_remove(index);
                return ok(0);
            }
            if !gui.hooks.iter().any(|h| h.handle == args[0] && h.proc_va != 0) {
                // ERROR_INVALID_HOOK_HANDLE
                drop(shared);
                ctx.shared.borrow_mut().last_error = 1404;
                return ok(0);
            }
            crate::win32::llhook::unregister(shared.pid, args[0]);
            let gui = &mut shared.gui;
            if gui.running_hooks.iter().any(|r| r.handle == args[0]) {
                // Running: kept, passed over, until it returns (#793).
                for hook in gui.hooks.iter_mut().filter(|h| h.handle == args[0]) {
                    hook.proc_va = 0;
                }
            } else {
                gui.hooks.retain(|h| h.handle != args[0]);
            }
            ok(1)
        }
        "CallNextHookEx" => ok(call_next_hook(ctx, memory, args).unwrap_or(0)),
        // WH_SYSMSGFILTER, then WH_MSGFILTER (#802).
        "CallMsgFilterA" => ok(u32::from(crate::win32::inputhook::call_msg_filter(ctx, memory, args[0], args[1]))),
        "SetTimer" => {
            // A UINT_PTR: a 64-bit program's id whole (#307).
            let id = crate::win32::x64::whole(ctx, args[1]);
            let mut shared = ctx.shared.borrow_mut();
            let now = shared.ticks();
            let id = if args[0] == 0 {
                0x7000 + shared.gui.timers.len() as u64
            } else {
                id
            };
            shared
                .gui
                .timers
                .retain(|t| !(t.hwnd == args[0] && t.id == id));
            shared.gui.timers.push(GuestTimer {
                hwnd: args[0],
                thread: memory.current_thread(),
                id,
                interval: args[2],
                proc_va: args[3],
                due: now + args[2].max(10) as u64,
            });
            drop(shared);
            ok(crate::win32::x64::give_back(ctx, id))
        }
        "KillTimer" => {
            // The timer of a window that is no more (#856).
            if args[0] != 0 && names_no_window(ctx, args[0]) {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
                return ok(0);
            }
            let id = crate::win32::x64::whole(ctx, args[1]);
            let mut shared = ctx.shared.borrow_mut();
            let before = shared.gui.timers.len();
            shared
                .gui
                .timers
                .retain(|t| !(t.hwnd == args[0] && t.id == id));
            ok((before != shared.gui.timers.len()) as u32)
        }

        // ── Input state ──
        "GetFocus" => ok(ctx.shared.borrow().gui.focus_hwnd),
        "SetFocus" => ok(set_focus(ctx, memory, args[0])),
        "GetActiveWindow" => ok(ctx.shared.borrow().gui.active_hwnd),
        // The system's, whichever process's window it is (#138).
        "GetForegroundWindow" => ok(crate::win32::kobj::with(|k| k.foreground_window())),
        "SetActiveWindow" => {
            let previous = ctx.shared.borrow().gui.active_hwnd;
            activate(ctx, memory, args[0], 1);
            ok(previous)
        }
        "SetForegroundWindow" => ok(set_foreground_window(ctx, memory, args[0]) as u32),
        // FlashWindow(hwnd, invert): the previous state, whether active.
        "FlashWindow" => ok(flash_window(ctx, args[0], args[1] != 0)),
        // FlashWindowEx(FLASHWINFO*): cbSize, hwnd, dwFlags, uCount,
        // dwTimeout (the handle pointer-sized).
        "FlashWindowEx" => {
            let x64 = memory.ptr_size() == 8;
            let (hwnd_at, flags_at) = if x64 { (8, 16) } else { (4, 8) };
            let hwnd = memory.read_u32(args[0] + hwnd_at).unwrap_or(0);
            let flags = memory.read_u32(args[0] + flags_at).unwrap_or(0);
            // FLASHW_CAPTION (1), FLASHW_TRAY (2); FLASHW_STOP is 0.
            ok(flash_window(ctx, hwnd, flags & 2 != 0))
        }
        "AllowSetForegroundWindow" => {
            let pid = ctx.shared.borrow().pid;
            ok(crate::win32::kobj::with(|k| k.allow_foreground(pid, args[0])) as u32)
        }
        // (The lock only keeps background processes from taking the
        // foreground, which they may not here anyway.)
        "LockSetForegroundWindow" => ok(1),
        "GetCapture" => ok(ctx.shared.borrow().gui.capture),
        // DragDetect(hwnd, POINT pt in screen coordinates): the window has
        // the mouse while its loop runs; TRUE when the pointer left the
        // drag rectangle with the left button held (#742).
        "DragDetect" => {
            ctx.shared.borrow_mut().gui.capture = args[0];
            let dragged = drag_detect(ctx, memory, (a(1), a(2)), 0);
            // ReleaseCapture's: the window hears it lost the mouse.
            if args[0] != 0 && ctx.shared.borrow().gui.capture == args[0] {
                ctx.shared.borrow_mut().gui.capture = 0;
                send(ctx, memory, args[0], WM_CAPTURECHANGED, 0, 0);
            }
            ok(u32::from(dragged))
        }
        "SetCapture" => {
            if std::env::var_os("OTW_TRACE_INPUT").is_some() {
                eprintln!("[input] SetCapture {:#x} (was {:#x})", args[0], ctx.shared.borrow().gui.capture);
            }
            ok(set_capture(ctx, memory, args[0]))
        }
        "ReleaseCapture" => {
            if std::env::var_os("OTW_TRACE_INPUT").is_some() {
                eprintln!("[input] ReleaseCapture (was {:#x})", ctx.shared.borrow().gui.capture);
            }
            set_capture(ctx, memory, 0);
            ok(1)
        }
        "GetKeyState" | "GetAsyncKeyState" => {
            let shared = ctx.shared.borrow();
            let vk = (args[0] & 0xFF) as usize;
            // GetKeyState: as of the key messages taken; GetAsyncKeyState:
            // the keyboard now (`keystate`).
            let keys = if name == "GetKeyState" { &shared.gui.keys } else { &shared.gui.async_keys };
            let state = side_state(keys, vk).unwrap_or_else(|| key_state(keys, vk));
            ok(if name == "GetKeyState" {
                key_state_value(state)
            } else if state & 0x80 != 0 {
                0xFFFF_8000
            } else {
                0
            })
        }
        "GetKeyboardState" => {
            let mut keys = ctx.shared.borrow().gui.keys.clone();
            for vk in [0x14, 0x90, 0x91] {
                if vk < keys.len() {
                    keys[vk] = key_state(&keys, vk);
                }
            }
            for vk in 0xA0..=0xA5 {
                if let Some(state) = side_state(&keys, vk) {
                    keys[vk] = state;
                }
            }
            let _ = memory.write_bytes(args[0], &keys);
            ok(1)
        }
        "GetCursorPos" => {
            let (x, y) = ctx.shared.borrow().gui.cursor;
            let _ = memory.write_u32(args[0], x as u32);
            let _ = memory.write_u32(args[0] + 4, y as u32);
            ok(1)
        }
        "GetCursorInfo" => {
            // CURSORINFO { cbSize, flags, hCursor, ptScreenPos }: what
            // Qt's drag reads for the cursor to draw its drag image with.
            let shared = ctx.shared.borrow();
            let (x, y) = shared.gui.cursor;
            let handle = shared.gui.shown.cursor_handle();
            drop(shared);
            let wide = memory.ptr_size() == 8;
            let point = if wide { args[0] + 16 } else { args[0] + 12 };
            let _ = memory.write_u32(args[0] + 4, u32::from(handle != 0));
            let _ = memory.write_ptr(args[0] + 8, u64::from(handle));
            let _ = memory.write_u32(point, x as u32);
            let _ = memory.write_u32(point + 4, y as u32);
            ok(1)
        }
        "SetCursorPos" => {
            ctx.shared.borrow_mut().gui.cursor = (a(0), a(1));
            ok(1)
        }
        "ClipCursor" => ok(1),
        "SetCursor" => {
            // A cursor the program made shows its own image (#666: Qt's
            // drag cursors carry the dragged picture).
            let image = cursor_image(ctx, args[0]);
            let shared = ctx.shared.borrow();
            shared.gui.shown.set_cursor_image(args[0], image);
            ok(shared.gui.shown.set_cursor_handle(args[0]))
        }
        "GetCursor" => ok(ctx.shared.borrow().gui.shown.cursor_handle()),
        "GetDoubleClickTime" => ok(500),
        "GetKBCodePage" => ok(437),
        // SetProcessDefaultLayout(layout): LAYOUT_RTL mirrors the
        // windows made afterwards with no parent or owner;
        // GetProcessDefaultLayout(&layout) (#811).
        "SetProcessDefaultLayout" => {
            let mut shared = ctx.shared.borrow_mut();
            let set = rtl::set_process_layout(shared.ext.get_mut::<rtl::ProcessLayout>(), args[0]);
            match set {
                Ok(()) => ok(1),
                Err(error) => {
                    shared.last_error = error;
                    ok(0)
                }
            }
        }
        "GetProcessDefaultLayout" => {
            if args[0] == 0 {
                ctx.shared.borrow_mut().last_error = 998; // ERROR_NOACCESS
                return ok(0);
            }
            let layout = ctx.shared.borrow().ext.find::<rtl::ProcessLayout>().copied().unwrap_or_default();
            ok(u32::from(memory.write_u32(args[0], layout.0).is_some()))
        }

        // ── Caret ──
        "CreateCaret" => {
            create_caret(ctx, args[0], args[1], a(2), a(3));
            ok(1)
        }
        "SetCaretPos" => ok(u32::from(set_caret_pos(ctx, a(0), a(1)))),
        "GetCaretPos" => {
            let (x, y) = {
                let shared = ctx.shared.borrow();
                (shared.gui.caret.1, shared.gui.caret.2)
            };
            let _ = memory.write_u32(args[0], x as u32);
            let _ = memory.write_u32(args[0] + 4, y as u32);
            ok(1)
        }
        "ShowCaret" => ok(u32::from(show_caret(ctx, args[0], true))),
        "HideCaret" => ok(u32::from(show_caret(ctx, args[0], false))),
        "DestroyCaret" => ok(u32::from(destroy_caret(ctx, 0))),

        // ── Rectangles ──
        "SetRect" => {
            let _ = write_rect(memory, args[0], Rect::new(a(1), a(2), a(3), a(4)));
            ok(1)
        }
        "SetRectEmpty" => {
            let _ = write_rect(memory, args[0], Rect::default());
            ok(1)
        }
        "CopyRect" => {
            let rect = read_rect(memory, args[1]).unwrap_or_default();
            let _ = write_rect(memory, args[0], rect);
            ok(1)
        }
        "EqualRect" => ok((read_rect(memory, args[0]) == read_rect(memory, args[1])) as u32),
        "IsRectEmpty" => ok(read_rect(memory, args[0])
            .map(|r| r.is_empty())
            .unwrap_or(true) as u32),
        "InflateRect" => {
            let rect = read_rect(memory, args[0]).unwrap_or_default();
            let _ = write_rect(
                memory,
                args[0],
                Rect::new(
                    rect.left - a(1),
                    rect.top - a(2),
                    rect.right + a(1),
                    rect.bottom + a(2),
                ),
            );
            ok(1)
        }
        "OffsetRect" => {
            let rect = read_rect(memory, args[0]).unwrap_or_default();
            let _ = write_rect(memory, args[0], rect.offset(a(1), a(2)));
            ok(1)
        }
        "PtInRect" => ok(read_rect(memory, args[0])
            .map(|r| r.contains(a(1), a(2)))
            .unwrap_or(false) as u32),
        "IntersectRect" => {
            let r1 = read_rect(memory, args[1]).unwrap_or_default();
            let r2 = read_rect(memory, args[2]).unwrap_or_default();
            let result = r1.intersect(&r2);
            let _ = write_rect(memory, args[0], result);
            ok((!result.is_empty()) as u32)
        }
        "UnionRect" => {
            let r1 = read_rect(memory, args[1]).unwrap_or_default();
            let r2 = read_rect(memory, args[2]).unwrap_or_default();
            let result = r1.union(&r2);
            let _ = write_rect(memory, args[0], result);
            ok((!result.is_empty()) as u32)
        }
        "SubtractRect" => {
            let r1 = read_rect(memory, args[1]).unwrap_or_default();
            let r2 = read_rect(memory, args[2]).unwrap_or_default();
            let region = Region::from_rect(r1).subtract_rect(&r2);
            let result = if region.rects.len() == 1 {
                region.rects[0]
            } else {
                r1
            };
            let _ = write_rect(memory, args[0], result);
            ok((!result.is_empty()) as u32)
        }
        "FillRect" | "FrameRect" | "InvertRect" | "DrawFocusRect" => {
            let rect = read_rect(memory, args[1]).unwrap_or_default();
            let brush = if count > 2 { args[2] } else { 0 };
            let brush = if brush != 0 && brush <= 31 {
                SYSBRUSH_BASE + (brush - 1) * 4
            } else {
                brush
            };
            let fill = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.fill_of(&attrs, brush)
            };
            gdi::with_dc(ctx, memory, args[0], |target, dctx| {
                let device = dctx.rect(rect.left, rect.top, rect.right, rect.bottom);
                match name {
                    "FillRect" => target.fill_rect(
                        dctx.rect_rounded(rect.left, rect.top, rect.right, rect.bottom),
                        &fill,
                        gfx::R2_COPYPEN,
                        dctx.brush_origin(),
                        dctx.mono,
                    ),
                    "FrameRect" => {
                        let band = Region::from_rect(device).subtract_rect(&device.inflate(-1, -1));
                        for piece in band.rects {
                            target.fill_rect(
                                piece,
                                &fill,
                                gfx::R2_COPYPEN,
                                dctx.brush_origin(),
                                dctx.mono,
                            );
                        }
                    }
                    "InvertRect" => {
                        target.pat_blt(device, &gfx::Fill::Solid(0), 0x55, (0, 0), dctx.mono)
                    }
                    _ => {
                        // Dotted XOR rectangle.
                        let mut points = Vec::new();
                        for x in device.left..device.right {
                            points.push((x, device.top));
                            points.push((x, device.bottom - 1));
                        }
                        for y in device.top + 1..device.bottom - 1 {
                            points.push((device.left, y));
                            points.push((device.right - 1, y));
                        }
                        for (x, y) in points {
                            if (x + y) % 2 == 0 {
                                target.plot(x, y, 0xFFFFFF, 7);
                            }
                        }
                    }
                }
            });
            ok(1)
        }
        "DrawEdge" => {
            let rect = read_rect(memory, args[1]).unwrap_or_default();
            let edge = args[2];
            let colors = |outer_raised: bool| {
                if outer_raised {
                    (sys_color(22), sys_color(21))
                } else {
                    (sys_color(16), sys_color(20))
                }
            };
            gdi::with_dc(ctx, memory, args[0], |target, dctx| {
                let device = dctx.rect(rect.left, rect.top, rect.right, rect.bottom);
                let mut painter = Painter {
                    surface: target.surface,
                    clip: target.clip.clone(),
                    ox: 0,
                    oy: 0,
                    mirror: None,
                };
                let (otl, obr) = colors(edge & 0x1 != 0);
                let (itl, ibr) = if edge & 0x4 != 0 {
                    (sys_color(20), sys_color(16))
                } else {
                    (sys_color(21), sys_color(22))
                };
                painter.edge(device, otl, itl, obr, ibr);
            });
            ok(1)
        }
        "DrawIcon" => ok(1),

        // ── Text ──
        "DrawTextA" | "DrawTextExA" => {
            let length = a(2);
            let text = if length < 0 {
                read_cstr(memory, args[1])
            } else {
                memory
                    .read_bytes(args[1], length as usize)
                    .unwrap_or_default()
            };
            ok(gdi::draw_text_api(ctx, memory, args[0], &text, args[3], args[4]) as u32)
        }
        "GrayStringA" => {
            // GrayString(hdc, hbr, proc, data, count, x, y, cx, cy)
            let (hdc, brush, output_proc, data, length) = (args[0], args[1], args[2], args[3], a(4));
            let at = (a(5), a(6), a(7), a(8));
            ok(gray_string(ctx, memory, hdc, brush, output_proc, data, length, at))
        }
        "TabbedTextOutA" | "GetTabbedTextExtentA" => {
            let (hdc, text_va, length) = if name == "TabbedTextOutA" {
                (args[0], args[3], a(4))
            } else {
                (args[0], args[1], a(2))
            };
            let (tab_count, tabs_va) = if name == "TabbedTextOutA" {
                (args[5], args[6])
            } else {
                (args[3], args[4])
            };
            let text = memory
                .read_bytes(text_va, length.max(0) as usize)
                .unwrap_or_default();
            let tabs = tab_stops(memory, tab_count, tabs_va);
            // In a TrueType font the A functions are the W ones: each
            // piece DrawText's line, kerned (Windows, #890, run
            // 50469340782: TabbedTextOutA of "AVATAR To office" in DejaVu
            // Sans 16 inks 127 pixels and returns 128, as TabbedTextOutW
            // and DT_CALCRECT do, where TextOutA inks 135).
            if crate::win32::ttfont::is_truetype(ctx, hdc) && !crate::win32::emfdc::is_recording(ctx, hdc) {
                let at = (name == "TabbedTextOutA").then(|| (a(1), a(2)));
                return ok(crate::win32::ttfont::tabbed_text(ctx, memory, hdc, &crate::win32::unicode::ansi_to_wide(&text), &tabs, at));
            }
            let (_, height) = gdi::text_extent(ctx, hdc, b"X");
            let pieces: Vec<&[u8]> = text.split(|b| *b == b'\t').collect();
            let widths: Vec<i32> = pieces.iter().map(|part| gdi::text_extent(ctx, hdc, part).0).collect();
            let (offsets, x) = tab_offsets(&widths, &tabs, tab_default(ctx, hdc));
            let segments: Vec<(i32, Vec<u8>)> = offsets.into_iter().zip(pieces).map(|(at, part)| (at, part.to_vec())).collect();
            if name == "TabbedTextOutA" && crate::win32::emfdc::is_recording(ctx, hdc) {
                // On a metafile DC each run is an ExtTextOut, as Windows
                // draws it (#359).
                let (ox, oy) = (a(1), a(2));
                for (offset, part) in segments.iter().filter(|(_, part)| !part.is_empty()) {
                    crate::win32::emfdc::record_text_line(ctx, memory, hdc, ox + offset, oy, None, part);
                }
            } else if name == "TabbedTextOutA" {
                let (ox, oy) = (a(1), a(2));
                for (offset, part) in &segments {
                    gdi::text_line(ctx, memory, hdc, ox + offset, oy, &crate::win32::unicode::ansi_to_wide(part), None);
                }
            }
            ok(make_long(x, height))
        }

        // ── Resources ──
        "LoadStringA" => {
            let text = load_string_entry(ctx, memory, args[0], args[1], caller)
                .map(|(_, units)| crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &units))
                .unwrap_or_default();
            if args[2] == 0 || args[3] == 0 {
                return ok(0);
            }
            let copied = text.len().min(args[3] as usize - 1);
            let _ = write_cstr(memory, args[2], &text[..copied]);
            ok(copied as u32)
        }
        "LoadStringW" => ok(load_string_w(ctx, memory, args, caller)),
        "LoadCursorA" => {
            // A cursor of the program's own resources shows its image
            // (#709).
            if args[0] != 0 {
                let name = res_name(memory, args[1]);
                if let Some(image) = cursor_resource_image(memory, args[0], &name) {
                    return ok(new_cursor(ctx, Some(image)));
                }
            }
            // The system cursors (IDC_ARROW, IDC_SIZEWE and so on): one
            // shared handle each.
            if let Some(shape) = (args[1] < 0x10000).then(|| crate::win32::cursor::Shape::from_id(args[1])).flatten() {
                return ok(shape.handle());
            }
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_handle();
            ok(handle | 0x0050_0000)
        }
        "LoadIconA" => ok(load_icon(ctx, memory, args[0], args[1])),
        "LoadImageA" => {
            // LR_LOADFROMFILE: the name is a path to a .bmp file.
            if args[2] == 0 && args[5] & 0x10 != 0 {
                return ok(load_bitmap_file(ctx, memory, args[1], args[3] as i32, args[4] as i32));
            }
            if args[2] == 0 {
                let handle = load_bitmap(ctx, memory, args[0], args[1]);
                return ok(handle);
            }
            if args[2] == 1 {
                // IMAGE_ICON
                return ok(load_icon(ctx, memory, args[0], args[1]));
            }
            // IMAGE_CURSOR from a .cur or .ani file, or the program's
            // resources (#709).
            if args[2] == 2 && args[5] & 0x10 != 0 {
                return ok(load_cursor_file(ctx, memory, args[1]));
            }
            if args[2] == 2 && args[0] != 0 {
                let name = res_name(memory, args[1]);
                if let Some(image) = cursor_resource_image(memory, args[0], &name) {
                    return ok(new_cursor(ctx, Some(image)));
                }
            }
            // IMAGE_CURSOR: the system's OCR_* cursors.
            if args[2] == 2 && args[5] & 0x10 == 0 {
                if let Some(shape) = (args[1] < 0x10000).then(|| crate::win32::cursor::Shape::from_id(args[1])).flatten() {
                    return ok(shape.handle());
                }
            }
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_handle();
            ok(handle | 0x0050_0000)
        }
        "LoadBitmapA" => ok(load_bitmap(ctx, memory, args[0], args[1])),
        "DestroyCursor" | "DestroyIcon" => {
            ctx.shared.borrow_mut().ext.get_mut::<CursorImages>().0.remove(&args[0]);
            ok(1)
        }
        "LoadCursorFromFileA" => ok(load_cursor_file(ctx, memory, args[0])),
        "CreateCursor" => {
            // (instance, x hot spot, y, width, height, AND plane, XOR
            // plane): monochrome, rows padded to a WORD (#709).
            let (width, height) = (a(3), a(4));
            let plane = (width.clamp(0, 256) as usize).div_ceil(16) * 2 * height.clamp(0, 256) as usize;
            let and = memory.read_bytes(args[5], plane).unwrap_or_default();
            let xor = memory.read_bytes(args[6], plane).unwrap_or_default();
            let image = crate::win32::cursor::PointerImage::from_planes(width, height, &and, &xor, (a(1), a(2)));
            if image.is_none() {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                return ok(0);
            }
            ok(new_cursor(ctx, image))
        }
        "CreateIcon" | "CreateIconIndirect" => {
            let handle = ctx.shared.borrow_mut().alloc_handle() | 0x0050_0000;
            if name == "CreateIconIndirect" {
                if let Some(image) = icon_indirect_image(ctx, memory, args[0]) {
                    // An icon to draw, too (#875): Qt makes a window's
                    // icons so and gives them with WM_SETICON.
                    let mut shared = ctx.shared.borrow_mut();
                    shared.gui.icons.insert(handle, crate::win32::icon::Icon::of_pointer(&image));
                    shared.ext.get_mut::<CursorImages>().0.insert(handle, std::sync::Arc::new(image));
                }
            }
            ok(handle)
        }

        // ── System ──
        "GetSystemMetrics" => {
            let (sw, sh) = ctx.shared.borrow().gui.screen;
            ok(system_metric(args[0], sw, sh) as u32)
        }
        "GetSysColor" => ok(gfx::rgb_to_colorref(sys_color(args[0]))),
        "GetSysColorBrush" => ok(SYSBRUSH_BASE + args[0].min(30) * 4),
        "SystemParametersInfoA" => {
            if let Some(answer) = hover_parameter(&mut ctx.shared.borrow_mut().gui, memory, args[0], args[1], args[2]) {
                return ok(answer);
            }
            // High contrast, sticky keys, animations, notices' time (#553).
            if let Some(answer) = crate::win32::access::system_parameter(ctx, memory, args[0], args[2], args[3], false) {
                return ok(answer);
            }
            match args[0] {
                0x30 => {
                    let (sw, sh) = ctx.shared.borrow().gui.screen;
                    let _ = write_rect(memory, args[2], Rect::new(0, 0, sw, sh - TASKBAR_HEIGHT));
                }
                // SPI_GETICONTITLELOGFONT
                0x1F => {
                    let _ = memory.write_bytes(args[2], &system_logfont());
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
                SPI_SETDESKWALLPAPER => return ok(set_desk_wallpaper(ctx, memory, args[2], args[3])),
                SPI_GETDESKWALLPAPER => {
                    if args[2] == 0 || args[1] == 0 {
                        return ok(0);
                    }
                    // In the code page for the program (best fits), in
                    // UTF-8 for OTW's own call: a W caller's path whole
                    // (#782).
                    let image = crate::win32::crt::path_out(ctx, memory, desk_wallpaper(ctx).image.as_bytes());
                    let copied = image.len().min(args[1] as usize - 1);
                    let _ = write_cstr(memory, args[2], &image[..copied]);
                    return ok(1);
                }
                _ => {
                    if args[2] != 0 && args[0] & 0x1 == 0 && args[0] < 0x1000 {
                        let _ = memory.write_u32(args[2], 0);
                    }
                }
            }
            ok(1)
        }
        "MessageBeep" => {
            crate::win32::dlls::registry::message_beep(ctx);
            ok(1)
        }
        "MessageBoxA" => {
            let text = read_cstr(memory, args[1]);
            let caption = read_cstr(memory, args[2]);
            ok(crate::win32::controls::message_box(
                ctx, memory, args[0], &text, &caption, args[3],
            ))
        }
        // No help engine: HELP_QUIT (closing a help window that is not
        // open) succeeds; requests to show help fail.
        "WinHelpA" => ok(u32::from(args[2] == 2)),
        "GetShellWindow" => ok(0),
        "RegisterWindowMessageA" | "RegisterClipboardFormatA" => {
            let text = String::from_utf8_lossy(&read_cstr(memory, args[0])).into_owned();
            ok(register_message(ctx, &text))
        }

        // ── Strings ──
        "CharNextA" => {
            let byte = memory.read_bytes(args[0], 1).map(|b| b[0]).unwrap_or(0);
            ok(if byte == 0 { args[0] } else { args[0] + 1 })
        }
        "CharPrevA" => ok(if args[1] > args[0] {
            args[1] - 1
        } else {
            args[0]
        }),
        "CharUpperA" | "CharLowerA" => {
            if args[0] < 0x10000 {
                let ch = args[0] as u8;
                return ok(if name == "CharUpperA" {
                    ch.to_ascii_uppercase()
                } else {
                    ch.to_ascii_lowercase()
                } as u32);
            }
            let text = read_cstr(memory, args[0]);
            let converted = if name == "CharUpperA" {
                text.to_ascii_uppercase()
            } else {
                text.to_ascii_lowercase()
            };
            let _ = memory.write_bytes(args[0], &converted);
            ok(args[0])
        }
        "CharLowerBuffA" | "CharUpperBuffA" => {
            let bytes = memory
                .read_bytes(args[0], args[1] as usize)
                .unwrap_or_default();
            let converted = if name == "CharLowerBuffA" {
                bytes.to_ascii_lowercase()
            } else {
                bytes.to_ascii_uppercase()
            };
            let _ = memory.write_bytes(args[0], &converted);
            ok(args[1])
        }
        "OemToCharA" | "CharToOemA" => {
            // Between the code pages, as Windows converts (#787).
            let text = read_cstr(memory, args[0]);
            let converted = if name == "CharToOemA" { crate::win32::unicode::ansi_to_oem(&text) } else { crate::win32::unicode::oem_to_ansi(&text) };
            let _ = write_cstr(memory, args[1], &converted);
            ok(1)
        }
        "wsprintfA" => {
            let format = read_cstr(memory, args[1]);
            let text = crate::win32::controls::format_printf(memory, &format, &args[2..], None);
            let _ = write_cstr(memory, args[0], &text);
            Some(ApiOutcome::new(text.len() as u32, 0))
        }
        "wvsprintfA" => {
            let format = read_cstr(memory, args[1]);
            let text = crate::win32::controls::format_printf(memory, &format, &[], Some(args[2]));
            let _ = write_cstr(memory, args[0], &text);
            ok(text.len() as u32)
        }

        // ── Scroll bars ──
        "SetScrollRange" | "SetScrollPos" | "GetScrollPos" | "GetScrollRange" | "ShowScrollBar"
        | "EnableScrollBar" | "SetScrollInfo" | "GetScrollInfo" => {
            scroll_api(ctx, memory, name, args, count)
        }

        // ── DDE / MDI ──
        "UnpackDDElParam" => {
            if args[2] != 0 {
                let _ = memory.write_u32(args[2], args[1] & 0xFFFF);
            }
            if args[3] != 0 {
                let _ = memory.write_u32(args[3], args[1] >> 16);
            }
            ok(1)
        }
        "ReuseDDElParam" => ok(make_long(args[3] as i32, args[4] as i32)),
        "TranslateMDISysAccel" => ok(0),
        "CopyAcceleratorTableA" => crate::win32::menu::dispatch(ctx, memory, name, args, count),
        _ => None,
    }
}

/// A window property's name. A global atom names the same property as its
/// string.
fn prop_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32) -> String {
    if va < 0x10000 {
        let atom = va.checked_sub(0xC000).and_then(|index| ctx.shared.borrow().global_atoms.get(index as usize).cloned());
        match atom {
            Some(name) => name.to_ascii_lowercase(),
            None => format!("#{va}"),
        }
    } else {
        String::from_utf8_lossy(&read_cstr(memory, va)).to_ascii_lowercase()
    }
}

pub fn write_message(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    va: u32,
    message: GuestMessage,
) {
    if va == 0 {
        return;
    }
    let (time, (x, y)) = {
        let mut shared = ctx.shared.borrow_mut();
        let time = shared.ticks() as u32;
        shared.gui.message_time = time;
        (time, shared.gui.cursor)
    };
    // MSG in the process's layout (pointer-sized hwnd, wParam, lParam).
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, va);
    let values = [message.hwnd, message.message, message.wparam, message.lparam, time, x as u32, y as u32];
    for (index, value) in values.into_iter().enumerate() {
        view.set(memory, index, value);
    }
}

/// Write the MSG a message loop's GetMessage or PeekMessage fetched: a
/// character message's wParam in the code page for the A function, as
/// UTF-16 for the W one (`wide`), #691.
fn write_fetched(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32, message: GuestMessage, wide: bool) {
    let code_page = crate::win32::unicode::input_code_page(ctx);
    let wparam = crate::win32::unicode::fetched_wparam(message.message, message.wparam, wide, code_page);
    write_message(ctx, memory, va, GuestMessage { wparam, ..message });
}

pub fn read_message(memory: &mut dyn GuestMemory, va: u32) -> GuestMessage {
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, va);
    GuestMessage {
        hwnd: view.get32(memory, 0),
        message: view.get32(memory, 1),
        wparam: view.get32(memory, 2),
        lparam: view.get32(memory, 3),
    }
}

/// Send WM_PAINT now if the window has a pending update.
pub fn update_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let needs = {
        let mut shared = ctx.shared.borrow_mut();
        let nc = shared.gui.window(hwnd).map(|w| w.nc_dirty).unwrap_or(false);
        if nc && is_visible_chain(&shared.gui, hwnd) {
            if let Some(w) = shared.gui.window_mut(hwnd) {
                w.nc_dirty = false;
            }
            paint_nc(&mut shared, hwnd);
        }
        shared
            .gui
            .window(hwnd)
            .map(|w| !w.update.is_empty())
            .unwrap_or(false)
            && is_visible_chain(&shared.gui, hwnd)
    };
    if needs {
        dispatch_message(
            ctx,
            memory,
            GuestMessage {
                hwnd,
                message: WM_PAINT,
                wparam: 0,
                lparam: 0,
            },
        );
    }
}

/// Scroll a window's client area by moving surface pixels and child
/// windows, invalidating what was uncovered.
fn scroll_window(ctx: &ApiContext, hwnd: u32, dx: i32, dy: i32, rect: Option<Rect>) {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let Some(window) = shared.gui.window(hwnd).cloned() else {
        return;
    };
    // A mirrored window's rectangle is mirrored on its surface and its
    // content moves the other way there; its children's x (from its
    // right edge) moves as asked (#811).
    let child_dx = dx;
    let (dx, rect) = if rtl::mirrored(&window) {
        (-dx, rect.map(|r| rtl::client_rect_flip(&window, r.normalized())))
    } else {
        (dx, rect)
    };
    let (cw, ch) = client_size(&window);
    let area = rect
        .unwrap_or(Rect::new(0, 0, cw, ch))
        .intersect(&Rect::new(0, 0, cw, ch));
    if rect.is_none() {
        for child in children(&shared.gui, hwnd) {
            if let Some(child_window) = shared.gui.window_mut(child) {
                child_window.x += child_dx;
                child_window.y += dy;
            }
        }
    }
    if let Some((top, ox, oy, clip)) = dc_geometry(&shared.gui, hwnd, true) {
        if let Some(surface) = shared.gdi.surfaces.get_mut(&top) {
            let source = surface.clone();
            let dest = area.offset(dx, dy).intersect(&area).offset(ox, oy);
            let clip = clip.intersect_rect(&dest);
            for band in &clip.rects {
                for y in band.top..band.bottom {
                    for x in band.left..band.right {
                        if let Some(pixel) = source.get(x - dx, y - dy) {
                            surface.put(x, y, pixel);
                        }
                    }
                }
            }
            shared.gui.mark_dirty();
        }
    }
    // Invalidate the uncovered strips.
    let moved = area.offset(dx, dy).intersect(&area);
    let exposed = Region::from_rect(area).subtract_rect(&moved);
    for piece in exposed.rects {
        invalidate(&mut shared.gui, hwnd, Some(piece), true, false);
    }
    // Pending update regions move with the content.
    if let Some(w) = shared.gui.window_mut(hwnd) {
        w.update.offset(dx, dy);
    }
    if rect.is_none() {
        for child in children(&shared.gui, hwnd) {
            invalidate_all(&mut shared.gui, child);
        }
    }
    shared.gui.mark_dirty();
}

fn scroll_api(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
    count: usize,
) -> Option<ApiOutcome> {
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let hwnd = args[0];
    let bar = args[1];
    let is_ctl = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| w.class.eq_ignore_ascii_case("ScrollBar"))
        .unwrap_or(false);
    let index = if bar == 2 || is_ctl {
        0
    } else {
        bar.min(1) as usize
    };
    let redraw = |ctx: &ApiContext| {
        let mut shared = ctx.shared.borrow_mut();
        if is_ctl {
            invalidate(&mut shared.gui, hwnd, None, true, false);
        } else if let Some(w) = shared.gui.window_mut(hwnd) {
            w.nc_dirty = true;
            shared.gui.mark_dirty();
        }
    };
    match name {
        "SetScrollRange" => {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                let entry = &mut w.scroll[index];
                entry.0 = args[2] as i32;
                entry.1 = args[3] as i32;
                entry.2 = entry.2.clamp(entry.0, entry.1.max(entry.0));
            }
            if args[4] != 0 {
                redraw(ctx);
            }
            // Win95 shows or hides standard bars when the range changes.
            if !is_ctl && bar != 2 {
                let show = args[3] as i32 > args[2] as i32;
                show_scroll_bar(ctx, memory, hwnd, bar, show);
            }
            ok(1)
        }
        "SetScrollPos" => {
            let previous = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(hwnd) else {
                    return ok(0);
                };
                let entry = &mut w.scroll[index];
                let previous = entry.2;
                entry.2 = (args[2] as i32).clamp(entry.0, entry.1.max(entry.0));
                previous
            };
            if args[3] != 0 {
                redraw(ctx);
            }
            ok(previous as u32)
        }
        "GetScrollPos" => ok(ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.scroll[index].2 as u32)
            .unwrap_or(0)),
        "GetScrollRange" => {
            let (min, max) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| (w.scroll[index].0, w.scroll[index].1))
                .unwrap_or((0, 0));
            let _ = memory.write_u32(args[2], min as u32);
            let _ = memory.write_u32(args[3], max as u32);
            ok(1)
        }
        "ShowScrollBar" => {
            if bar == 3 {
                show_scroll_bar(ctx, memory, hwnd, 0, args[2] != 0);
                show_scroll_bar(ctx, memory, hwnd, 1, args[2] != 0);
            } else if bar == 2 {
                show_window(ctx, memory, hwnd, if args[2] != 0 { 5 } else { 0 });
            } else {
                show_scroll_bar(ctx, memory, hwnd, bar, args[2] != 0);
            }
            ok(1)
        }
        // EnableScrollBar(hwnd, bar, arrows): ESB_ENABLE_BOTH 0 enables
        // both arrows, ESB_DISABLE_LTUP 1 and ESB_DISABLE_RTDN 2 disable
        // one more (after one the other disables the bar), both 3;
        // SB_BOTH both bars. FALSE when nothing changes. A scroll bar
        // control with both disabled is a disabled window, and says 8
        // then. (#859: Windows Server 2022 and 2025, run 50364178613.)
        "EnableScrollBar" => {
            let arrows = (args[2] & 3) as u8;
            let (changed, enable) = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(hwnd) else {
                    return ok(0);
                };
                let bars: &[usize] = if bar == 3 && !is_ctl { &[0, 1] } else { core::slice::from_ref(&index) };
                let mut changed = false;
                for &i in bars {
                    let now = enable_scroll_bar_arrows(w.scroll_disabled[i], arrows);
                    changed |= w.scroll_disabled[i] != now;
                    w.scroll_disabled[i] = now;
                }
                let disable = w.scroll_disabled[0] == ESB_DISABLE_BOTH;
                (changed, (is_ctl && changed && w.disabled != disable).then_some(!disable))
            };
            if let Some(enable) = enable {
                enable_window(ctx, memory, hwnd, enable);
            }
            if changed {
                redraw(ctx);
            }
            ok(if enable == Some(false) { 8 } else { changed as u32 })
        }
        "SetScrollInfo" => {
            let mask = memory.read_u32(args[2] + 4).unwrap_or(0);
            let min = memory.read_u32(args[2] + 8).unwrap_or(0) as i32;
            let max = memory.read_u32(args[2] + 12).unwrap_or(0) as i32;
            let page = memory.read_u32(args[2] + 16).unwrap_or(0);
            let pos = memory.read_u32(args[2] + 20).unwrap_or(0) as i32;
            let position = {
                let mut shared = ctx.shared.borrow_mut();
                let Some(w) = shared.gui.window_mut(hwnd) else {
                    return ok(0);
                };
                let entry = &mut w.scroll[index];
                if mask & 0x1 != 0 {
                    entry.0 = min;
                    entry.1 = max;
                }
                if mask & 0x2 != 0 {
                    entry.3 = page;
                }
                if mask & 0x4 != 0 {
                    entry.2 = pos;
                }
                // (The last position is a page short of the range's end:
                // a bar at 20 given 0..5 with a page of 10 is at 0, and
                // still there when it is given 0..100 again. #859: run
                // 50364178613.)
                *entry = (entry.0, entry.1, scroll_position(entry.0, entry.1, entry.3, entry.2), entry.3);
                entry.2
            };
            if !is_ctl && bar != 2 && mask & 0x3 != 0 {
                let (min, max, _, page) = ctx
                    .shared
                    .borrow()
                    .gui
                    .window(hwnd)
                    .map(|w| w.scroll[index])
                    .unwrap_or((0, 0, 0, 0));
                let needed = if page > 0 {
                    max - min + 1 > page as i32
                } else {
                    max > min
                };
                // SIF_DISABLENOSCROLL keeps an unneeded bar visible,
                // disabled, and enables it again once there is something
                // to scroll (#859, run 50364178613).
                if mask & 0x8 != 0 {
                    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                        w.scroll_disabled[index] = if needed { 0 } else { ESB_DISABLE_BOTH };
                    }
                }
                show_scroll_bar(ctx, memory, hwnd, bar, needed || mask & 0x8 != 0);
            }
            if args[3] != 0 {
                redraw(ctx);
            }
            ok(position as u32)
        }
        "GetScrollInfo" => {
            let ((min, max, pos, page), track) = ctx
                .shared
                .borrow()
                .gui
                .window(hwnd)
                .map(|w| (w.scroll[index], if is_ctl { None } else { w.scroll_track[index] }))
                .unwrap_or(((0, 0, 0, 0), None));
            let values = [min as u32, max as u32, page, pos as u32, track.unwrap_or(pos) as u32];
            for (offset, value) in values.iter().enumerate() {
                let _ = memory.write_u32(args[2] + 8 + offset as u32 * 4, *value);
            }
            ok(1)
        }
        _ => None,
    }
}

pub fn show_scroll_bar(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    bar: u32,
    show: bool,
) {
    let bit = if bar == 1 { WS_VSCROLL } else { WS_HSCROLL };
    let changed = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(w) = shared.gui.window_mut(hwnd) else {
            return;
        };
        let had = w.style & bit != 0;
        if had == show {
            false
        } else {
            if show {
                w.style |= bit;
            } else {
                w.style &= !bit;
            }
            true
        }
    };
    if changed {
        // The client area changed size: behave like SWP_FRAMECHANGED.
        set_window_pos(
            ctx,
            memory,
            hwnd,
            0,
            0,
            0,
            0,
            0,
            0x1 | 0x2 | 0x4 | 0x10 | 0x20,
        );
    }
}

pub fn system_metric(index: u32, sw: i32, sh: i32) -> i32 {
    match index {
        0 => sw,
        1 => sh,
        2 | 3 | 9 | 10 | 20 | 21 => SCROLL_SIZE,
        4 => CAPTION_HEIGHT,
        5 | 6 => 1,
        7 | 8 => FIXED_FRAME,
        11 | 12 | 13 | 14 => 32,
        15 => MENU_HEIGHT,
        16 => sw,
        17 => sh - TASKBAR_HEIGHT - CAPTION_HEIGHT,
        19 => 1,
        // The least a window is: a caption between two frames, over a
        // client area 120 wide (#925).
        28 | 34 => min_track_metric(SYSTEM_FRAME).0,
        29 | 35 => min_track_metric(SYSTEM_FRAME).1,
        30 => CAPTION_BUTTON.0,
        31 => CAPTION_BUTTON.1,
        32 | 33 => SIZE_FRAME,
        36 | 37 => 4,
        38 | 39 => 75,
        43 => 3,
        45 | 46 => 2,
        49 | 50 => CAPTION_ICON,
        51 => CAPTION_HEIGHT,
        52 => SMALL_CAPTION_BUTTON.0,
        53 => SMALL_CAPTION_BUTTON.1,
        54 | 55 => MENU_BUTTON,
        // A minimized window's size (160 x 28 on Windows, #896).
        57 => 160,
        58 => 28,
        // SM_CXFOCUSBORDER, SM_CYFOCUSBORDER.
        83 | 84 => 1,
        59 => max_track_metric((sw, sh), SYSTEM_FRAME).0,
        60 => max_track_metric((sw, sh), SYSTEM_FRAME).1,
        // A maximized window: the work area and its frames (1040 x 736
        // of Windows' 1024 x 768 with a taskbar 48 high).
        61 => sw + 2 * SYSTEM_FRAME,
        62 => sh - TASKBAR_HEIGHT + 2 * SYSTEM_FRAME,
        68 => DRAG_WIDTH,
        69 => DRAG_HEIGHT,
        71 | 72 => MENU_CHECK,
        // The virtual screen (all monitors: the one): Firefox takes the
        // part of it no window covers for where its windows show, and with
        // none stops drawing them as hidden.
        78 => sw,
        79 => sh,
        // Monitors; all of the same colour format.
        80 | 81 => 1,
        92 => PADDED_BORDER,
        _ => 0,
    }
}

/// Whether SetWindowPlacement shows a window before it places it: a
/// hidden window shown at its normal size (SW_SHOWNORMAL, SW_SHOW,
/// SW_RESTORE, SW_SHOWDEFAULT) is visible by the time it gets the
/// WM_SIZE of its new size. Programs lay their bars out there by what is
/// visible (Notepad++ counts its rebar only when IsWindowVisible says so,
/// and lays out nothing again after it is shown).
fn placement_shows_first(hidden: bool, show: u32) -> bool {
    hidden && matches!(show, 1 | 5 | 9 | 10)
}

/// GrayString, drawn as Windows draws it, through GDI calls (so a
/// metafile DC records them, #359): the text (or the output procedure's
/// drawing) white on black in a monochrome bitmap of a memory DC, ANDed
/// with a brush of alternate pixels, then blitted (DSPDxax) so that the
/// pixels left set take the brush's colour and the others stay as they
/// were. `at` is x, y, cx, cy; a size of 0 is the text's. Without a
/// brush, the window text's (COLOR_WINDOWTEXT), as the documentation says.
#[allow(clippy::too_many_arguments)]
fn gray_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, brush: u32, output_proc: u32, data: u32, length: i32, at: (i32, i32, i32, i32)) -> u32 {
    let gdi_call = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    };
    let (x, y, mut cx, mut cy) = at;
    // lpData is the string without an output procedure, and for the size.
    let text = if output_proc != 0 && (length == -1 || (cx != 0 && cy != 0)) {
        Vec::new()
    } else if length <= 0 {
        read_cstr(memory, data)
    } else {
        memory.read_bytes(data, length as usize).unwrap_or_default()
    };
    if cx == 0 || cy == 0 {
        let (w, h) = gdi::text_extent(ctx, hdc, &text);
        if cx == 0 {
            cx = w;
        }
        if cy == 0 {
            cy = h;
        }
    }
    if cx <= 0 || cy <= 0 {
        return 0;
    }
    let memdc = gdi_call(memory, "CreateCompatibleDC", &[hdc]);
    if memdc == 0 {
        return 0;
    }
    let bitmap = gdi_call(memory, "CreateBitmap", &[cx as u32, cy as u32, 1, 1, 0]);
    let old_bitmap = gdi_call(memory, "SelectObject", &[memdc, bitmap]);
    let black = gdi_call(memory, "GetStockObject", &[4]); // BLACK_BRUSH
    let old_brush = gdi_call(memory, "SelectObject", &[memdc, black]);
    gdi_call(memory, "PatBlt", &[memdc, 0, 0, cx as u32, cy as u32, 0x00F0_0021]); // PATCOPY
    gdi_call(memory, "SetTextColor", &[memdc, 0xFF_FFFF]);
    gdi_call(memory, "SetBkColor", &[memdc, 0]);
    let font = gdi_call(memory, "GetCurrentObject", &[hdc, 6]); // OBJ_FONT
    let old_font = if font != 0 { gdi_call(memory, "SelectObject", &[memdc, font]) } else { 0 };
    let result = if output_proc != 0 {
        let data = crate::win32::x64::whole(ctx, data);
        memory.call_guest_wide(output_proc, &[u64::from(memdc), data, u64::from(length.max(0) as u32)]).unwrap_or(0) as u32
    } else {
        let va = scratch(ctx, text.len() as u32 + 1);
        let _ = memory.write_bytes(va, &text);
        gdi_call(memory, "TextOutA", &[memdc, 0, 0, va, text.len() as u32]);
        free_scratch(ctx, va);
        1
    };
    if old_font != 0 {
        gdi_call(memory, "SelectObject", &[memdc, old_font]);
    }
    // The 0x55/0xAA brush, ANDed in (DPa).
    let rows = scratch(ctx, 16);
    let _ = memory.write_bytes(rows, &(0..8).flat_map(|y| [if y % 2 == 0 { 0x55 } else { 0xAA }, 0]).collect::<Vec<u8>>());
    let pattern = gdi_call(memory, "CreateBitmap", &[8, 8, 1, 1, rows]);
    free_scratch(ctx, rows);
    let gray = gdi_call(memory, "CreatePatternBrush", &[pattern]);
    gdi_call(memory, "SelectObject", &[memdc, gray]);
    gdi_call(memory, "PatBlt", &[memdc, 0, 0, cx as u32, cy as u32, 0x000A_0329]);
    gdi_call(memory, "SelectObject", &[memdc, old_brush]);
    // Onto the DC: set pixels the brush's colour (DSPDxax), with the
    // monochrome source's 1s white and 0s black.
    let brush = if brush != 0 { brush } else { gdi::SYSBRUSH_BASE + 8 * 4 };
    let saved_brush = gdi_call(memory, "SelectObject", &[hdc, brush]);
    let fg = gdi_call(memory, "SetTextColor", &[hdc, 0]);
    let bg = gdi_call(memory, "SetBkColor", &[hdc, 0xFF_FFFF]);
    gdi_call(memory, "BitBlt", &[hdc, x as u32, y as u32, cx as u32, cy as u32, memdc, 0, 0, 0x00E2_0746]);
    gdi_call(memory, "SetTextColor", &[hdc, fg]);
    gdi_call(memory, "SetBkColor", &[hdc, bg]);
    gdi_call(memory, "SelectObject", &[hdc, saved_brush]);
    gdi_call(memory, "SelectObject", &[memdc, old_bitmap]);
    gdi_call(memory, "DeleteObject", &[bitmap]);
    gdi_call(memory, "DeleteObject", &[gray]);
    gdi_call(memory, "DeleteObject", &[pattern]);
    gdi_call(memory, "DeleteDC", &[memdc]);
    result
}

/// For tests: a module at `base` (a PE image's headers) whose resources
/// hold one resource, of type `kind` and id `name`, with `data` at RVA
/// 0x2000 (`find_resource` gives `base + 0x2000`).
#[cfg(test)]
pub(crate) fn resource_module(memory: &mut dyn GuestMemory, base: u32, kind: u32, name: u32, data: &[u8]) {
    let _ = memory.write_u32(base + 0x3c, 0x80);
    let _ = memory.write_bytes(base + 0x80, b"PE\0\0");
    let optional = base + 0x98;
    let _ = memory.write_bytes(optional, &0x10bu16.to_le_bytes());
    let _ = memory.write_u32(optional + 92, 16);
    let _ = memory.write_u32(optional + 96 + 16, 0x1000);
    let root = base + 0x1000;
    // Three levels (type, name, language), one entry each.
    for (at, id, value) in [(0, kind, 0x8000_0018), (0x18, name, 0x8000_0030), (0x30, 0x409, 0x48)] {
        let _ = memory.write_bytes(root + at + 12, &[0, 0, 1, 0]);
        let _ = memory.write_u32(root + at + 16, id);
        let _ = memory.write_u32(root + at + 20, value);
    }
    let _ = memory.write_u32(root + 0x48, 0x2000);
    let _ = memory.write_u32(root + 0x4c, data.len() as u32);
    let _ = memory.write_bytes(base + 0x2000, data);
}

#[cfg(test)]
mod tests {
    #[test]
    fn thread_messages_wait_for_their_thread() {
        let mut gui = crate::win32::GuiState::default();
        let message = crate::win32::GuestMessage { hwnd: 0, message: 0x9000, wparam: 1, lparam: 2 };
        gui.thread_posted.push_back((1, message));
        assert!(super::messages_for(&gui, 0, 1));
        assert!(!super::messages_for(&gui, 0, 4), "another thread's loop does not get it");
    }

    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::{GuestWindow, SentMessage};

    /// Memory of a thread (`thread`) that records the guest calls made.
    #[derive(Default)]
    struct HookedThread {
        bytes: std::collections::BTreeMap<u32, u8>,
        calls: Vec<(u32, Vec<u32>)>,
        thread: u32,
    }
    impl GuestMemory for HookedThread {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            self.calls.push((func, args.to_vec()));
            Some(0)
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
    }

    /// #621: the system caret shows once ShowCaret has undone CreateCaret's
    /// hiding and every HideCaret since (the desktop opens clipboard
    /// history by a caret that shows); ShowCaret and HideCaret of a window
    /// without it fail; DestroyCaret ends it.
    #[test]
    fn the_caret_shows_after_as_many_show_carets_as_hides() {
        let ctx = ApiContext::default();
        let mut memory = HookedThread::default();
        let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
        assert_eq!(call("ShowCaret", &[0x10]), 0, "no caret yet");
        assert_eq!(call("CreateCaret", &[0x10, 0, 2, 14]), 1);
        call("SetCaretPos", &[5, 6]);
        assert_eq!(ctx.shared.borrow().gui.caret, (0x10, 5, 6, 2, 14, false), "hidden until shown");
        assert_eq!(call("ShowCaret", &[0x10]), 1);
        assert!(ctx.shared.borrow().gui.caret.5);
        assert_eq!(call("ShowCaret", &[0x20]), 0, "another window's");
        call("HideCaret", &[0]);
        call("HideCaret", &[0x10]);
        call("ShowCaret", &[0x10]);
        assert!(!ctx.shared.borrow().gui.caret.5, "hidden twice, shown once");
        call("ShowCaret", &[0]);
        assert!(ctx.shared.borrow().gui.caret.5);
        assert_eq!(call("DestroyCaret", &[]), 1);
        assert_eq!(ctx.shared.borrow().gui.caret.0, 0);
        assert_eq!(call("DestroyCaret", &[]), 0);
    }

    /// #126: Qt's event dispatcher sets a WH_GETMESSAGE hook on its thread
    /// and is woken for posted events again only from there. Each message
    /// PeekMessage or GetMessage returns goes to the thread's hooks first
    /// (HC_ACTION, PM_REMOVE or not, the MSG); other threads' messages do
    /// not.
    #[test]
    fn get_message_hooks_see_their_threads_messages() {
        const HOOK: u32 = 0x5800_0ed0;
        const MSG: u32 = 0x10_0000;
        let ctx = ApiContext::default();
        fn call(ctx: &ApiContext, memory: &mut HookedThread, name: &str, args: &[u32]) -> Option<ApiOutcome> {
            dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0)
        }
        let mut qt = HookedThread { thread: 4120, ..Default::default() };
        let hook = call(&ctx, &mut qt, "SetWindowsHookExA", &[3, HOOK, 0, 4120]).unwrap().value;
        assert_ne!(hook, 0);
        let post = |ctx: &ApiContext, message: u32| ctx.shared.borrow_mut().gui.posted.push_back(GuestMessage { hwnd: 0, message, wparam: 0, lparam: 0 });

        post(&ctx, 0x401);
        assert_eq!(call(&ctx, &mut qt, "PeekMessageA", &[MSG, 0, 0, 0, 0]).unwrap().value, 1);
        assert_eq!(qt.calls, vec![(HOOK, vec![0, 0, MSG])], "PM_NOREMOVE");
        assert_eq!(call(&ctx, &mut qt, "PeekMessageA", &[MSG, 0, 0, 0, 1]).unwrap().value, 1);
        assert_eq!(qt.calls[1], (HOOK, vec![0, 1, MSG]), "PM_REMOVE");
        assert_eq!(qt.read_u32(MSG + 4), Some(0x401), "the hook is given the message");
        // Nothing to return: no call.
        assert_eq!(call(&ctx, &mut qt, "PeekMessageA", &[MSG, 0, 0, 0, 1]).unwrap().value, 0);
        assert_eq!(qt.calls.len(), 2);

        // Another thread's PeekMessage: not this hook's.
        let mut other = HookedThread { thread: 4100, ..Default::default() };
        post(&ctx, 0x402);
        assert_eq!(call(&ctx, &mut other, "PeekMessageA", &[MSG, 0, 0, 0, 1]).unwrap().value, 1);
        assert!(other.calls.is_empty());

        // Unhooked: no more calls.
        assert_eq!(call(&ctx, &mut qt, "UnhookWindowsHookEx", &[hook]).unwrap().value, 1);
        post(&ctx, 0x403);
        assert_eq!(call(&ctx, &mut qt, "PeekMessageA", &[MSG, 0, 0, 0, 1]).unwrap().value, 1);
        assert_eq!(qt.calls.len(), 2);
    }

    /// A message GetMessage or PeekMessage(PM_REMOVE) takes gives the
    /// thread its extra information, as Windows 10.0.26100 does
    /// (scripts/windows-oracle/wpfuser.cpp, #460): after
    /// SetMessageExtraInfo(0x55), taking a posted WM_USER or WM_KEYDOWN
    /// leaves GetMessageExtraInfo 0. PM_NOREMOVE takes nothing; another
    /// thread's is its own.
    #[test]
    fn taking_a_message_gives_the_thread_its_extra_information() {
        const MSG: u32 = 0x10_0000;
        let ctx = ApiContext::default();
        // (A 32-bit program's calls: the extra information's through the
        // shared code's 32-bit path, as its imports go.)
        fn call(ctx: &ApiContext, memory: &mut HookedThread, name: &str, args: &[u32]) -> u32 {
            crate::win32::x86::call(ctx, memory, "USER32.dll", name, args)
                .or_else(|| dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0))
                .unwrap()
                .value
        }
        let mut thread = HookedThread { thread: 4120, ..Default::default() };
        let mut other = HookedThread { thread: 4100, ..Default::default() };
        assert_eq!(call(&ctx, &mut other, "SetMessageExtraInfo", &[0x77]), 0);
        for message in [0x0400, WM_KEYDOWN] {
            assert_eq!(call(&ctx, &mut thread, "SetMessageExtraInfo", &[0x55]), 0);
            ctx.shared.borrow_mut().gui.posted.push_back(GuestMessage { hwnd: 0, message, wparam: 0, lparam: 0 });
            assert_eq!(call(&ctx, &mut thread, "PeekMessageA", &[MSG, 0, 0, 0, 0]), 1);
            assert_eq!(call(&ctx, &mut thread, "GetMessageExtraInfo", &[]), 0x55, "PM_NOREMOVE");
            assert_eq!(call(&ctx, &mut thread, "PeekMessageA", &[MSG, 0, 0, 0, 1]), 1);
            assert_eq!(call(&ctx, &mut thread, "GetMessageExtraInfo", &[]), 0, "{message:#x} taken");
        }
        assert_eq!(call(&ctx, &mut other, "GetMessageExtraInfo", &[]), 0x77);
    }

    /// #137: the mouse over a window is made a message by the window's own
    /// thread, since that calls its window procedure (WM_NCHITTEST,
    /// WM_SETCURSOR): another thread looking for messages leaves it. VLC's
    /// threads that looked first ran Qt's window procedure for Qt's
    /// windows, and Qt took each for a thread of its own (an adopted
    /// QThread) in the middle of the interface's work.
    #[test]
    fn the_mouse_over_a_window_is_routed_by_the_windows_thread() {
        const PROC: u32 = 0x5800_1000;
        const MSG: u32 = 0x10_0000;
        let (qt, other) = (crate::win32::tid::new_thread(0x2004), crate::win32::tid::new_thread(0x2004));
        let ctx = ApiContext::default();
        let window = GuestWindow { hwnd: 0x10, visible: true, x: 100, y: 100, width: 300, height: 200, wndproc: PROC, thread: qt, ..Default::default() };
        ctx.shared.borrow_mut().gui.windows.push(window);
        ctx.shared.borrow_mut().gui.push_input(RawInput::Move { x: 150, y: 160 });
        let peek = |ctx: &ApiContext, memory: &mut HookedThread| dispatch(ctx, memory, &ImportName::ByName("PeekMessageA".into()), &[MSG, 0, 0, 0, 1], 0).unwrap().value;

        let mut vlc = HookedThread { thread: other, ..Default::default() };
        assert_eq!(peek(&ctx, &mut vlc), 0, "not this thread's");
        assert!(vlc.calls.is_empty(), "no window procedure ran on it");
        assert_eq!(ctx.shared.borrow().gui.input.len(), 1, "the event waits");
        assert!(!messages_for(&ctx.shared.borrow().gui, 0, other));
        assert!(messages_for(&ctx.shared.borrow().gui, 0, qt));

        let mut gui = HookedThread { thread: qt, ..Default::default() };
        assert_eq!(peek(&ctx, &mut gui), 1);
        // (The test's window procedure answers HTNOWHERE: a non-client move.)
        assert_eq!((gui.read_u32(MSG), gui.read_u32(MSG + 4)), (Some(0x10), Some(WM_NCMOUSEMOVE)));
        assert!(gui.calls.iter().any(|(func, args)| *func == PROC && args[1] == WM_NCHITTEST), "hit-tested on the window's thread");

        // Keys go to the focus's queue: any thread may.
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x10;
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: 0x41, down: true, ch: None, origin: None, given: None });
        assert_eq!(peek(&ctx, &mut vlc), 0, "the key's message is the window's");
        assert!(ctx.shared.borrow().gui.input.is_empty());
        // A window whose thread ended: whoever looks.
        let ended = crate::win32::tid::new_thread(0x2004);
        crate::win32::tid::thread_ended(ended);
        ctx.shared.borrow_mut().gui.windows[0].thread = ended;
        ctx.shared.borrow_mut().gui.push_input(RawInput::Move { x: 151, y: 160 });
        assert!(take_input_for(&ctx, other).is_some());
    }

    #[test]
    fn a_hidden_window_placed_and_shown_is_visible_when_sized() {
        for show in [1, 5, 9, 10] {
            assert!(placement_shows_first(true, show));
            // Already shown: placed as it is.
            assert!(!placement_shows_first(false, show));
        }
        // Hidden, minimized or maximized: placed first (a maximized
        // window's size is not the placement's).
        for show in [0, 2, 3, 6, 7] {
            assert!(!placement_shows_first(true, show));
        }
    }

    /// Memory anywhere in the address space, as thread `.1` sees it.
    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>, u32);
    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn current_thread(&self) -> u32 {
            self.1
        }
    }

    const PROGRESS_PROC: u32 = 0x7000_0100;
    const PBM_SETPOS: u32 = 0x0402;
    const PBM_GETPOS: u32 = 0x0408;

    /// A context with a progress bar `hwnd` made by thread `thread`.
    fn with_progress_bar(hwnd: u32, thread: u32) -> ApiContext {
        let ctx = ApiContext {
            procs: std::rc::Rc::new([(PROGRESS_PROC, "OTW_ProgressProc".to_string())].into_iter().collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow {
            hwnd,
            thread,
            class: "msctls_progress32".into(),
            wndproc: PROGRESS_PROC,
            width: 200,
            height: 16,
            extra: vec![0; 16],
            ..Default::default()
        });
        ctx
    }

    /// Thread `.1`'s memory, noting the calls into the program.
    struct Calling(Sparse, Vec<(u32, Vec<u32>)>);
    impl Calling {
        fn new(thread: u32) -> Self {
            Self(Sparse(Default::default(), thread), Vec::new())
        }
    }
    impl GuestMemory for Calling {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn current_thread(&self) -> u32 {
            self.0.1
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            self.1.push((func, args.to_vec()));
            Some(0)
        }
    }

    const SEND_CALLBACK: u32 = 0x0040_6000;

    #[test]
    fn send_message_callback_to_a_window_of_the_callers_thread_calls_back_at_once() {
        let hwnd = 0x2000;
        let ctx = with_progress_bar(hwnd, 1);
        let mut memory = Calling::new(1);
        assert_eq!(send_message_callback(&ctx, &mut memory, false, &[hwnd, PBM_SETPOS, 40, 0, SEND_CALLBACK, 0x77]), 1);
        // (hwnd, message, data, result): PBM_SETPOS answers the old position.
        assert_eq!(memory.1, [(SEND_CALLBACK, vec![hwnd, PBM_SETPOS, 0x77, 0])]);
        send_message_callback(&ctx, &mut memory, true, &[hwnd, PBM_GETPOS, 0, 0, SEND_CALLBACK, 0x78]);
        assert_eq!(memory.1[1], (SEND_CALLBACK, vec![hwnd, PBM_GETPOS, 0x78, 40]));
        assert!(ctx.shared.borrow().gui.sent.is_empty(), "nothing left to deliver");
        // No such window: nothing sent, nothing called.
        assert_eq!(send_message_callback(&ctx, &mut memory, false, &[0x5000, PBM_GETPOS, 0, 0, SEND_CALLBACK, 0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 1400);
        assert_eq!(memory.1.len(), 2);
    }

    #[test]
    fn send_message_callback_to_another_threads_window_calls_back_on_the_senders_next_message_retrieval() {
        // #309: SendMessageCallback was a stub; its callback never ran.
        let hwnd = 0x2000;
        let ctx = with_progress_bar(hwnd, 2);
        let mut sender = Calling::new(1);
        // Not waited for: the call returns before the window has it.
        assert_eq!(send_message_callback(&ctx, &mut sender, false, &[hwnd, PBM_SETPOS, 40, 0, SEND_CALLBACK, 0x77]), 1);
        assert_eq!(send_message_callback(&ctx, &mut sender, false, &[hwnd, PBM_GETPOS, 0, 0, SEND_CALLBACK, 0x78]), 1);
        assert!(sender.1.is_empty());
        assert!(!send_callbacks(&ctx, &mut sender), "not answered yet");
        assert!(messages_for(&ctx.shared.borrow().gui, 0, 2), "the window's thread has messages");
        // The window's thread delivers them, in order, and calls nothing.
        let mut receiver = Calling::new(2);
        assert!(deliver_sent(&ctx, &mut receiver));
        assert!(receiver.1.is_empty());
        assert!(messages_for(&ctx.shared.borrow().gui, 0, 1), "the sender is woken for its callbacks");
        // The sender's next look for messages calls back with the results.
        assert!(send_callbacks(&ctx, &mut sender));
        assert_eq!(sender.1, [(SEND_CALLBACK, vec![hwnd, PBM_SETPOS, 0x77, 0]), (SEND_CALLBACK, vec![hwnd, PBM_GETPOS, 0x78, 40])]);
        assert!(ctx.shared.borrow().gui.sent.is_empty());
        assert!(!messages_for(&ctx.shared.borrow().gui, 0, 1));
    }

    fn sent(from: u32, hwnd: u32, message: u32, wparam: u32) -> SentMessage {
        SentMessage { from, hwnd, message, wparam, whole: (u64::from(wparam), 0, 0), ..Default::default() }
    }

    /// Two processes: one with a progress bar made by its thread 2, in
    /// its own range of window handles, and one that talks to it.
    fn two_processes() -> (ApiContext, ApiContext, u32) {
        let (owner, other) = crate::win32::kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
        let hwnd = crate::win32::kobj::window_slot(owner) << crate::win32::kobj::HWND_SLOT_SHIFT | 0x1000;
        let receiver = with_progress_bar(hwnd, 2);
        receiver.shared.borrow_mut().pid = owner;
        crate::win32::kobj::with(|k| k.add_window(hwnd, owner));
        let sender = ApiContext::default();
        sender.shared.borrow_mut().pid = other;
        (receiver, sender, hwnd)
    }

    #[test]
    fn a_message_sent_from_another_process_runs_on_the_windows_thread_and_is_answered() {
        use crate::win32::xmsg::{self, Kind, Message};
        let (receiver, sender, hwnd) = two_processes();
        let (owner, other) = (receiver.shared.borrow().pid, sender.shared.borrow().pid);
        assert_eq!(xmsg::other_process(&sender, hwnd), Some(owner));
        assert_eq!(xmsg::other_process(&receiver, hwnd), None, "its own window");
        assert_eq!(window_owner(&sender, hwnd), (owner, crate::win32::tid::first_thread(owner)), "its thread not noted: the first thread");
        assert_eq!(window_owner(&receiver, hwnd), (owner, 2));
        let send = |message, wparam| Message { id: 0, high: (0, 0), from: other, thread: 1, hwnd, message, wparam, lparam: 0, wide: false, kind: Kind::Sent, data: None };
        let id = xmsg::deliver_to(owner, send(PBM_SETPOS, 40));
        // The receiving process's thread 1 does not deliver it: the
        // window is thread 2's, which is told it has a message.
        let mut thread1 = Sparse(Default::default(), 1);
        deliver_sent(&receiver, &mut thread1);
        assert_eq!(xmsg::take_answer(id), None);
        assert!(messages_for(&receiver.shared.borrow().gui, 0, 2));
        let mut thread2 = Sparse(Default::default(), 2);
        assert!(deliver_sent(&receiver, &mut thread2));
        assert_eq!(xmsg::take_answer(id).map(|r| r.result), Some(0), "PBM_SETPOS answers the old position");
        let id = xmsg::deliver_to(owner, send(PBM_GETPOS, 0));
        deliver_sent(&receiver, &mut thread2);
        assert_eq!(xmsg::take_answer(id).map(|r| r.result), Some(40));
        assert!(receiver.shared.borrow().gui.sent.is_empty() && receiver.shared.borrow().gui.remote.is_empty());
    }

    #[test]
    fn another_process_is_told_the_thread_that_made_a_window() {
        // Issue #111: a window made by a second thread of process B (an
        // installer's progress window, Firefox's windows): process A's
        // GetWindowThreadProcessId named B's first thread.
        let (b, a) = crate::win32::kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
        let maker = ApiContext {
            procs: std::rc::Rc::new([(PROGRESS_PROC, "OTW_ProgressProc".to_string())].into_iter().collect()),
            builtin: std::rc::Rc::new([("OTW_ProgressProc".to_string(), PROGRESS_PROC)].into_iter().collect()),
            ..ApiContext::default()
        };
        maker.shared.borrow_mut().pid = b;
        let asker = ApiContext::default();
        asker.shared.borrow_mut().pid = a;
        let first = crate::win32::tid::first_thread(b);
        let second = crate::win32::tid::new_thread(b);
        let params = |class: &str| CreateParams { class: class.into(), title: b"Progress".to_vec(), style: WS_POPUP, width: 100, height: 20, ..CreateParams::default() };
        let mut on_second = Sparse(Default::default(), second);
        let hwnd = create_window(&maker, &mut on_second, params("msctls_progress32"));
        assert_ne!(hwnd, 0);
        assert_eq!(window_owner(&asker, hwnd), (b, second), "the thread that made it");
        assert_eq!(window_owner(&maker, hwnd), (b, second), "its own process agrees");
        let mut on_first = Sparse(Default::default(), first);
        let main = create_window(&maker, &mut on_first, params("msctls_progress32"));
        assert_eq!(window_owner(&asker, main), (b, first));
        // A window whose thread was not noted: the process's first thread.
        let unnoted = crate::win32::kobj::window_slot(b) << crate::win32::kobj::HWND_SLOT_SHIFT | 0x7FF0;
        crate::win32::kobj::with(|k| k.add_window(unnoted, b));
        assert_eq!(window_owner(&asker, unnoted), (b, first));
        crate::win32::kobj::with(|k| k.end(b, 0));
    }

    /// #557, #558: WinForms makes its ComboBox of a superclass of
    /// COMBOBOX (`WindowsForms10.COMBOBOX.app...`, the combo's procedure)
    /// with WS_VSCROLL for its drop-down list. The window is a combo box
    /// all the same: closed to its field's height, and no scroll bar of
    /// its own (the field keeps its whole width and the point right of it
    /// is no HTVSCROLL).
    #[test]
    fn a_superclassed_combo_box_is_a_combo_box_and_shows_no_scroll_bar() {
        const COMBO_PROC: u32 = 0x7F00_0100;
        let ctx = ApiContext {
            procs: std::rc::Rc::new([(COMBO_PROC, "OTW_ComboBoxProc".to_string())].into_iter().collect()),
            builtin: std::rc::Rc::new([("OTW_ComboBoxProc".to_string(), COMBO_PROC)].into_iter().collect()),
            ..ApiContext::default()
        };
        let class = "WindowsForms10.COMBOBOX.app.0.141b42a_r8_ad1";
        ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: class.into(), wndproc: COMBO_PROC, atom: 0xC124, ..Default::default() });
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x20, class: "Form".into(), width: 500, height: 400, visible: true, ..Default::default() });
        let mut memory = Sparse::default();
        // WS_VSCROLL | CBS_HASSTRINGS | CBS_AUTOHSCROLL | CBS_DROPDOWNLIST.
        let style = WS_CHILD | WS_VSCROLL | 0x200 | 0x40 | 3;
        let hwnd = create_window(&ctx, &mut memory, CreateParams { class: class.into(), style, parent: 0x20, width: 220, height: 106, ..CreateParams::default() });
        assert_ne!(hwnd, 0);
        let window = ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
        assert!(window.combo, "a combo box");
        // Its field in the System font until WM_SETFONT (#569).
        assert_eq!(window.height, crate::win32::gfx::system_face().height + 8, "closed to its field");
        assert_eq!(nc_insets(&window).2, 0, "no scroll bar right of the field");
        assert_ne!(nc_hit_test(&window, window.width - 2, 10), HTVSCROLL);
        // A plain window of a class of its own with WS_VSCROLL keeps its bar.
        let plain = GuestWindow { class: "Mine".into(), style: WS_CHILD | WS_VSCROLL, width: 220, height: 106, ..Default::default() };
        assert_eq!(nc_insets(&plain).2, SCROLL_SIZE);
    }

    /// A process that registered `class` (its procedure the progress
    /// bar's, built in) and made a window of it with `style`, `parent` and
    /// `title` on its first thread.
    fn process_with_window(class: &str, style: u32, parent: u32, title: &str) -> (ApiContext, u32) {
        let pid = crate::win32::kobj::with(|k| k.new_pid(1, false));
        let ctx = ApiContext {
            procs: std::rc::Rc::new([(PROGRESS_PROC, "OTW_ProgressProc".to_string())].into_iter().collect()),
            builtin: std::rc::Rc::new([("OTW_ProgressProc".to_string(), PROGRESS_PROC)].into_iter().collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().pid = pid;
        ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: class.into(), wndproc: PROGRESS_PROC, atom: 0xC123, ..Default::default() });
        let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
        let params = CreateParams { class: class.into(), title: title.as_bytes().to_vec(), style, parent, width: 10, height: 10, ..CreateParams::default() };
        let hwnd = create_window(&ctx, &mut memory, params);
        assert_ne!(hwnd, 0);
        (ctx, hwnd)
    }

    fn another_process() -> ApiContext {
        let asker = ApiContext::default();
        asker.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(1, false));
        asker
    }

    fn end_process(ctx: &ApiContext) {
        let pid = ctx.shared.borrow().pid;
        crate::win32::kobj::with(|k| k.end(pid, 0));
    }

    #[test]
    fn a_window_of_another_process_made_our_child_shows_what_it_draws_in_ours() {
        // Firefox's GPU process sizes its drawing by the browser window
        // (GetClientRect of another process's window), and the browser
        // process makes the GPU process's compositor window a child of its
        // own (SetParent across processes): the frames drawn for that
        // window go into the browser window (#206).
        let (browser, browser_hwnd) = process_with_window("OTW_Browser_206", WS_POPUP | WS_VISIBLE, 0, "Browser");
        let (gpu, compositor) = process_with_window("OTW_Compositor_206", WS_POPUP | WS_VISIBLE, 0, "");
        let browser_pid = browser.shared.borrow().pid;
        browser.shared.borrow_mut().gdi.surfaces.insert(browser_hwnd, crate::win32::gfx::Surface::new(10, 10, 32));
        let mut gpu_memory = Sparse(Default::default(), crate::win32::tid::first_thread(gpu.shared.borrow().pid));
        let mut browser_memory = Sparse(Default::default(), crate::win32::tid::first_thread(browser_pid));
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        // The browser process publishes its top-level windows when it
        // looks for messages.
        crate::win32::xmsg::take(&browser);
        assert_eq!(call(&gpu, &mut gpu_memory, "GetClientRect", &[browser_hwnd, 0x5000]), 1);
        assert_eq!(read_rect(&mut gpu_memory, 0x5000), Some(Rect::new(0, 0, 10, 10)));
        assert_eq!(call(&gpu, &mut gpu_memory, "IsWindowVisible", &[browser_hwnd]), 1);
        // The browser process takes the compositor window in.
        assert_ne!(call(&browser, &mut browser_memory, "SetParent", &[compositor, browser_hwnd]), 0);
        assert_eq!(crate::win32::embed::route(&gpu, compositor), Some((browser_pid, browser_hwnd, 0, 0)));
        // A frame drawn for it shows over the browser window once the
        // browser process looks for messages.
        let frame = crate::win32::embed::Frame { target: browser_hwnd, source: compositor, x: 2, y: 3, width: 2, height: 1, pixels: vec![0x123456, 0x654321], alpha: false };
        crate::win32::embed::post(browser_pid, frame);
        browser.shared.borrow_mut().gui.take_dirty();
        crate::win32::xmsg::take(&browser);
        assert!(browser.shared.borrow().gui.is_dirty(), "the desktop draws it");
        let shown = shown_on_screen(&browser, browser_hwnd);
        assert_eq!(shown[3 * 10 + 2], 0x123456);
        assert_eq!(shown[3 * 10 + 3], 0x654321);
        // Given back (SetParent to the desktop): it draws for itself
        // again, and its last frame goes from the browser window.
        call(&browser, &mut browser_memory, "SetParent", &[compositor, 0]);
        assert_eq!(crate::win32::embed::route(&gpu, compositor), None);
        crate::win32::xmsg::take(&browser);
        assert!(browser.shared.borrow().gdi.layers.is_empty());
        assert_eq!(shown_on_screen(&browser, browser_hwnd)[3 * 10 + 2], 0);
        end_process(&gpu);
        end_process(&browser);
    }

    /// Top-level window `top` as the desktop shows it: its surface with
    /// its layer over it, 0RGB.
    fn shown_on_screen(ctx: &ApiContext, top: u32) -> Vec<u32> {
        let shared = ctx.shared.borrow();
        let size = shared.gdi.surfaces.get(&top).map(|s| (s.width, s.height)).unwrap();
        let mut screen = crate::win32::gfx::Surface::new(size.0, size.1, 32);
        if let Some(shot) = crate::win32::gdi::compose_window(&shared, top, &mut screen, 0, 0, true) {
            shot.draw_on(&mut screen, 0, 0, &crate::win32::gfx::Region::empty());
        }
        screen.pixels.iter().map(|p| p & 0xFF_FFFF).collect()
    }

    #[test]
    fn a_windows_size_is_never_more_than_32767() {
        // #350: SetWindowPos and MoveWindow kept any i32 the program gave
        // as the window's size, and its surface followed.
        let (ctx, hwnd) = process_with_window("OTW_Big_350", WS_POPUP, 0, "");
        let pid = ctx.shared.borrow().pid;
        let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        call(&mut memory, "SetWindowPos", &[hwnd, 0, 0, 0, 0x7FFF_FFFF, 0x7FFF_FFFF, 0x0014]);
        let window = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height));
        assert_eq!(window, Some((WINDOW_SIZE_LARGEST, WINDOW_SIZE_LARGEST)));
        call(&mut memory, "MoveWindow", &[hwnd, 0, 0, 0x10_0000, 200, 0]);
        let window = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height));
        assert_eq!(window, Some((WINDOW_SIZE_LARGEST, 200)));
    }

    #[test]
    fn another_process_sees_a_popup_sized_and_shown_before_its_owner_looks_for_messages() {
        // Issue #266: Firefox's browser process makes a popup panel, sizes
        // and shows it, and the GPU process draws its first frame at once,
        // sizing its compositor window by the popup's client area
        // (GetClientRect of the browser's window). OTW told other
        // processes about a window only when its own process next looked
        // for messages: GetClientRect failed, the compositor window stayed
        // 1x1, the panel's only frame was composed into it, and the panel
        // stayed black.
        let (browser, popup) = process_with_window("OTW_Panel_266", WS_POPUP, 0, "");
        let browser_pid = browser.shared.borrow().pid;
        let mut browser_memory = Sparse(Default::default(), crate::win32::tid::first_thread(browser_pid));
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        let gpu = another_process();
        let mut gpu_memory = Sparse(Default::default(), crate::win32::tid::first_thread(gpu.shared.borrow().pid));
        // SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW
        call(&browser, &mut browser_memory, "SetWindowPos", &[popup, 0, 916, 80, 373, 133, 0x0054]);
        assert_eq!(call(&gpu, &mut gpu_memory, "GetClientRect", &[popup, 0x5000]), 1);
        assert_eq!(read_rect(&mut gpu_memory, 0x5000), Some(Rect::new(0, 0, 373, 133)));
        assert_eq!(call(&gpu, &mut gpu_memory, "IsWindowVisible", &[popup]), 1);
        // Hidden again: told at once too.
        call(&browser, &mut browser_memory, "ShowWindow", &[popup, 0]);
        assert_eq!(call(&gpu, &mut gpu_memory, "IsWindowVisible", &[popup]), 0);
        end_process(&gpu);
        end_process(&browser);
    }

    #[test]
    fn a_frame_from_another_process_stays_over_a_popup_that_paints_itself_black() {
        // Issue #266: Firefox's GPU process draws each popup panel in a
        // compositor window that the browser makes a child of the popup.
        // The popup's WM_PAINT fills its client area black (on Windows,
        // a transparent window's black is see-through, and the child's
        // DirectComposition content is above it anyway). OTW copied the
        // GPU process's frame into the popup's surface, so that fill drew
        // over it; the panel is static and no frame came again: a black
        // panel for good. A frame that came before the popup was shown
        // was clipped away, too.
        let (browser, popup) = process_with_window("OTW_Popup_266", WS_POPUP, 0, "");
        let (gpu, compositor) = process_with_window("OTW_Compositor_266", WS_POPUP, 0, "");
        let browser_pid = browser.shared.borrow().pid;
        let mut browser_memory = Sparse(Default::default(), crate::win32::tid::first_thread(browser_pid));
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        assert_ne!(call(&browser, &mut browser_memory, "SetParent", &[compositor, popup]), 0);
        // The panel's frame comes while the popup is still hidden.
        let frame = crate::win32::embed::Frame { target: popup, source: compositor, x: 0, y: 0, width: 10, height: 10, pixels: vec![0xFF_FFFF; 100], alpha: false };
        crate::win32::embed::post(browser_pid, frame);
        crate::win32::xmsg::take(&browser);
        // Then it shows, and paints itself black.
        call(&browser, &mut browser_memory, "ShowWindow", &[popup, 4]);
        let hdc = call(&browser, &mut browser_memory, "GetDC", &[popup]);
        let _ = browser_memory.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
        // (COLOR_WINDOWTEXT + 1: black.)
        call(&browser, &mut browser_memory, "FillRect", &[hdc, 0x6000, 9]);
        assert_eq!(browser.shared.borrow().gdi.surfaces[&popup].pixels[0] & 0xFF_FFFF, 0, "drawn on the popup");
        call(&browser, &mut browser_memory, "ReleaseDC", &[popup, hdc]);
        crate::win32::xmsg::take(&browser);
        let shown = shown_on_screen(&browser, popup);
        assert_eq!(shown[0], 0xFF_FFFF, "the panel, not the black under it");
        assert_eq!(shown[99], 0xFF_FFFF);
        // A shaped popup (SetWindowRgn, #259): the panel stops at the
        // region like anything else the popup shows.
        browser.shared.borrow_mut().gui.window_mut(popup).unwrap().region = Some(crate::win32::gfx::Region::from_rect(Rect::new(0, 0, 5, 10)));
        let shown = shown_on_screen(&browser, popup);
        assert_eq!(shown[4], 0xFF_FFFF, "inside the region");
        assert_eq!(shown[5], 0, "outside it");
        // The GPU process ends: its window goes, and the panel with it.
        end_process(&gpu);
        crate::win32::xmsg::take(&browser);
        assert!(browser.shared.borrow().gdi.layers.is_empty());
        end_process(&browser);
    }

    /// #630: a visible top-level window of 40 by 30 pixels, its client
    /// area white, and a child of it.
    fn caret_scene() -> (ApiContext, Sparse, u32, u32) {
        let (ctx, top) = process_with_window("OTW_Caret_630", WS_POPUP | WS_VISIBLE, 0, "");
        let pid = ctx.shared.borrow().pid;
        let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
        let params = CreateParams { class: "OTW_Caret_630".into(), style: WS_CHILD | WS_VISIBLE, parent: top, x: 20, y: 10, width: 10, height: 10, ..CreateParams::default() };
        let child = create_window(&ctx, &mut memory, params);
        {
            let mut shared = ctx.shared.borrow_mut();
            let window = shared.gui.window_mut(top).unwrap();
            (window.width, window.height) = (40, 30);
            let mut surface = crate::win32::gfx::Surface::new(40, 30, 24);
            surface.pixels.fill(0xFF_FFFF);
            shared.gdi.surfaces.insert(top, surface);
        }
        (ctx, memory, top, child)
    }

    /// Window `top` composed at (0, 0) of a black screen at `now_us`.
    fn composed_at(ctx: &ApiContext, top: u32, now_us: u64) -> (Vec<u32>, Option<u64>) {
        let shared = ctx.shared.borrow();
        let surface = &shared.gdi.surfaces[&top];
        let mut screen = crate::win32::gfx::Surface::new(40, 30, 24);
        let shot = crate::win32::gdi::shoot_window_at(&shared, top, now_us).unwrap();
        let due = shot.caret_due();
        shot.compose(surface, &mut screen, 0, 0, true);
        (screen.pixels, due)
    }

    /// #630: a program that draws no caret of its own (a terminal, a
    /// custom editor) shows the system caret: an XOR of its rectangle at
    /// its place in the window's client area, on for GetCaretBlinkTime
    /// milliseconds from ShowCaret or SetCaretPos, then off as long.
    #[test]
    fn the_system_caret_blinks_as_an_xor_of_its_rectangle() {
        let (ctx, mut memory, top, _) = caret_scene();
        let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
        assert_eq!(call("SetCaretPos", &[1, 1]), 0, "no caret yet");
        call("CreateCaret", &[top, 0, 2, 10]);
        call("SetCaretPos", &[5, 6]);
        let at = |pixels: &[u32], x: i32, y: i32| pixels[(y * 40 + x) as usize];
        let since = ctx.shared.borrow().gui.caret_since;
        let (pixels, due) = composed_at(&ctx, top, since);
        assert_eq!((at(&pixels, 5, 6), due), (0xFF_FFFF, None), "hidden until ShowCaret");
        call("ShowCaret", &[top]);
        let since = ctx.shared.borrow().gui.caret_since;
        let blink = u64::from(crate::win32::caret::BLINK_MS) * 1000;
        for period in 0..4u64 {
            for now in [since + period * blink, since + (period + 1) * blink - 1] {
                let (pixels, due) = composed_at(&ctx, top, now);
                let on = period % 2 == 0;
                let caret = if on { 0 } else { 0xFF_FFFF };
                assert_eq!(at(&pixels, 5, 6), caret, "period {period}");
                assert_eq!(at(&pixels, 6, 15), caret, "its bottom right pixel");
                assert_eq!(at(&pixels, 7, 6), 0xFF_FFFF, "2 pixels wide");
                assert_eq!(at(&pixels, 5, 16), 0xFF_FFFF, "10 tall");
                assert_eq!(pixels.iter().filter(|&&p| p == 0).count(), if on { 20 } else { 0 });
                assert_eq!(due, Some(since + (period + 1) * blink));
            }
        }
        // Moved: on again from then, at its new place.
        let (pixels, _) = composed_at(&ctx, top, since + blink);
        assert_eq!(at(&pixels, 5, 6), 0xFF_FFFF, "off");
        call("SetCaretPos", &[30, 2]);
        let moved = ctx.shared.borrow().gui.caret_since;
        let (pixels, _) = composed_at(&ctx, top, moved);
        assert_eq!((at(&pixels, 5, 6), at(&pixels, 30, 2)), (0xFF_FFFF, 0));
        // HideCaret: none; the surface itself never has it.
        call("HideCaret", &[top]);
        assert_eq!(composed_at(&ctx, top, moved).0.iter().filter(|&&p| p == 0).count(), 0);
        assert!(ctx.shared.borrow().gdi.surfaces[&top].pixels.iter().all(|&p| p == 0xFF_FFFF));
        // SetCaretBlinkTime(INFINITE): always on.
        call("ShowCaret", &[top]);
        let modern = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::modern::dispatch(ctx, memory, name, args).unwrap().value;
        assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 530);
        modern(&ctx, &mut memory, "SetCaretBlinkTime", &[u32::MAX]);
        let (pixels, due) = composed_at(&ctx, top, moved + 7 * blink);
        assert_eq!((at(&pixels, 30, 2), due), (0, None));
    }

    /// #655: GetCaretBlinkTime starts from the user's CursorBlinkRate
    /// (Control Panel\Desktop, a REG_SZ of milliseconds, -1 for none) and
    /// the system caret blinks at it; SetCaretBlinkTime is system-wide:
    /// another program's GetCaretBlinkTime and caret follow it, until
    /// log-off, when the user's rate counts again (it is not saved).
    #[test]
    fn the_caret_blinks_at_the_users_rate_and_set_caret_blink_time_is_everyones() {
        let (ctx, mut memory, top, _) = caret_scene();
        let (other, mut other_memory, other_top, _) = caret_scene();
        crate::win32::registry::set_current_user(&["HKEY_USERS".into(), "S-1-5-21-655-655-655-1001".into()]);
        let desktop = "HKEY_CURRENT_USER\\Control Panel\\Desktop";
        let modern = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::modern::dispatch(ctx, memory, name, args).unwrap().value;
        assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 530, "Windows' default without one");
        crate::win32::registry::set_string(desktop, "CursorBlinkRate", b"300");
        assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 300);
        let shown = |ctx: &ApiContext, memory: &mut Sparse, top: u32| {
            for (name, args) in [("CreateCaret", vec![top, 0, 2, 10]), ("SetCaretPos", vec![5, 6]), ("ShowCaret", vec![top])] {
                dispatch(ctx, memory, &ImportName::ByName(name.into()), &args, 0).unwrap();
            }
            ctx.shared.borrow().gui.caret_since
        };
        let since = shown(&ctx, &mut memory, top);
        assert_eq!(composed_at(&ctx, top, since).1, Some(since + 300_000), "its caret blinks at the user's rate");
        let other_since = shown(&other, &mut other_memory, other_top);
        // Another program sets it: every caret, every program's answer.
        assert_eq!(modern(&other, &mut other_memory, "SetCaretBlinkTime", &[800]), 1);
        assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 800);
        assert_eq!(composed_at(&ctx, top, since).1, Some(since + 800_000));
        let (pixels, due) = composed_at(&ctx, top, since + 500_000);
        assert_eq!((pixels[6 * 40 + 5], due), (0, Some(since + 800_000)), "still on at 500 ms");
        let other_since_now = other.shared.borrow().gui.caret_since;
        assert!(other_since_now >= other_since);
        assert_eq!(composed_at(&other, other_top, other_since_now).1, Some(other_since_now + 800_000));
        // The user's rate changed meanwhile: what was set this session wins.
        crate::win32::registry::set_string(desktop, "CursorBlinkRate", b"-1");
        assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 800);
        // Log-off (and on): the user's rate again, -1 none.
        crate::win32::security::store::end_session();
        assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), u32::MAX);
        crate::win32::registry::delete_value(desktop, "CursorBlinkRate");
        assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 530);
    }

    /// #630: CreateCaret with a bitmap XORs the bitmap (its size, not the
    /// width and height asked for); `(HBITMAP)1` is a grey caret; a
    /// child's caret is in its own client area and clipped to it.
    #[test]
    fn a_bitmap_or_grey_caret_and_a_childs_caret() {
        let (ctx, mut memory, top, child) = caret_scene();
        let mut bitmap = crate::win32::gfx::Surface::new(3, 2, 24);
        bitmap.pixels.copy_from_slice(&[0xFF_FFFF, 0, 0x00_FF00, 0, 0xFF_FFFF, 0]);
        let handle = ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: bitmap, dib: None }));
        let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
        call("CreateCaret", &[top, handle, 9, 9]);
        call("SetCaretPos", &[1, 1]);
        call("ShowCaret", &[0]);
        let at = |pixels: &[u32], x: i32, y: i32| pixels[(y * 40 + x) as usize];
        let since = ctx.shared.borrow().gui.caret_since;
        let (pixels, _) = composed_at(&ctx, top, since);
        assert_eq!([at(&pixels, 1, 1), at(&pixels, 2, 1), at(&pixels, 3, 1)], [0, 0xFF_FFFF, 0xFF_00FF]);
        assert_eq!([at(&pixels, 1, 2), at(&pixels, 2, 2), at(&pixels, 3, 2)], [0xFF_FFFF, 0, 0xFF_FFFF]);
        assert_eq!(at(&pixels, 4, 1), 0xFF_FFFF, "the bitmap's 3 pixels wide, not 9");
        assert_eq!(at(&pixels, 1, 3), 0xFF_FFFF);
        call("CreateCaret", &[top, 1, 2, 2]);
        call("ShowCaret", &[0]);
        let since = ctx.shared.borrow().gui.caret_since;
        assert_eq!(at(&composed_at(&ctx, top, since).0, 0, 0), 0x7F_7F7F, "grey");
        // The child's caret: at (20, 10) of the top-level window, cut at
        // the child's edge.
        call("CreateCaret", &[child, 0, 4, 20]);
        call("SetCaretPos", &[8, 0]);
        call("ShowCaret", &[child]);
        let since = ctx.shared.borrow().gui.caret_since;
        let (pixels, _) = composed_at(&ctx, top, since);
        assert_eq!((at(&pixels, 28, 10), at(&pixels, 29, 19)), (0, 0));
        assert_eq!((at(&pixels, 30, 10), at(&pixels, 28, 20), at(&pixels, 0, 0)), (0xFF_FFFF, 0xFF_FFFF, 0xFF_FFFF));
        assert_eq!(pixels.iter().filter(|&&p| p == 0).count(), 2 * 10);
    }

    /// #630: Windows hides the caret while its window paints (BeginPaint
    /// to EndPaint), and destroys it with its window.
    #[test]
    fn the_caret_hides_while_its_window_paints_and_goes_with_it() {
        let (ctx, mut memory, top, child) = caret_scene();
        let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
        call("CreateCaret", &[child, 0, 1, 5]);
        call("ShowCaret", &[child]);
        let shown = || ctx.shared.borrow().gui.caret.5;
        let hdc = call("BeginPaint", &[top, 0x7000]);
        assert!(shown(), "another window painting");
        call("EndPaint", &[top, 0x7000]);
        let hdc_child = call("BeginPaint", &[child, 0x7100]);
        assert_ne!(hdc_child, 0);
        assert!(!shown(), "hidden while its window paints");
        let since = ctx.shared.borrow().gui.caret_since;
        assert!(composed_at(&ctx, top, since).0.iter().all(|&p| p != 0));
        call("EndPaint", &[child, 0x7100]);
        assert!(shown(), "shown again after");
        // Hidden by the program as well: EndPaint does not show it.
        call("BeginPaint", &[child, 0x7100]);
        call("HideCaret", &[child]);
        call("EndPaint", &[child, 0x7100]);
        assert!(!shown());
        call("ShowCaret", &[child]);
        assert!(shown());
        let _ = hdc;
        // Destroying the window (its parent) ends the caret.
        call("DestroyWindow", &[top]);
        assert_eq!(ctx.shared.borrow().gui.caret.0, 0);
        assert_eq!(call("ShowCaret", &[0]), 0);
    }

    /// #646: programs that draw their own caret keep a system caret only
    /// to tell IMEs and screen readers where the insertion point is, and
    /// show one caret, their own. Scintilla (Notepad++) creates it from an
    /// all-black monochrome bitmap (CreateBitmap(1, h, 1, 1, zeros)) and
    /// shows it when it draws with GDI: an XOR with black changes nothing,
    /// in either phase of its blink.
    #[test]
    fn scintillas_black_bitmap_caret_shows_nothing() {
        let (ctx, mut memory, top, _) = caret_scene();
        // Its bits: zeros (the memory is zero where nothing was written).
        let bitmap = crate::win32::dispatch_with_memory(&ctx, &mut memory, "GDI32.dll", &ImportName::ByName("CreateBitmap".into()), &[1, 15, 1, 1, 0x5000], 0).unwrap().value;
        assert_ne!(bitmap, 0);
        let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
        call("CreateCaret", &[top, bitmap, 1, 15]);
        call("ShowCaret", &[top]);
        call("SetCaretPos", &[6, 2]);
        assert!(ctx.shared.borrow().gui.caret.5, "shown, as Scintilla shows it");
        let since = ctx.shared.borrow().gui.caret_since;
        let blink = u64::from(crate::win32::caret::BLINK_MS) * 1000;
        for now in [since, since + blink, since + 2 * blink + 7] {
            let (pixels, _) = composed_at(&ctx, top, now);
            assert!(pixels.iter().all(|&p| p == 0xFF_FFFF), "nothing drawn at {now}: the program's own caret is the only one");
        }
    }

    /// #646: Qt and Firefox create the system caret and move it with
    /// their insertion point (IME windows and screen readers follow it)
    /// but never ShowCaret it: nothing is drawn, and no frame is asked for
    /// its blink.
    #[test]
    fn a_caret_created_and_moved_but_never_shown_draws_nothing() {
        let (ctx, mut memory, top, _) = caret_scene();
        let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
        call("CreateCaret", &[top, 0, 1, 16]);
        for x in [4, 9, 14] {
            assert_eq!(call("SetCaretPos", &[x, 3]), 1);
        }
        let since = ctx.shared.borrow().gui.caret_since;
        let blink = u64::from(crate::win32::caret::BLINK_MS) * 1000;
        for now in [since, since + blink] {
            let (pixels, due) = composed_at(&ctx, top, now);
            assert!(pixels.iter().all(|&p| p == 0xFF_FFFF));
            assert_eq!(due, None, "no blink to compose frames for");
        }
        // Where it is still tells (GetCaretPos, the caret's GUI thread info).
        let (hwnd, x, y, ..) = ctx.shared.borrow().gui.caret;
        assert_eq!((hwnd, x, y), (top, 14, 3));
    }

    /// Top-level window `top` composed at (0, 0) of a screen of its size
    /// filled with `behind`, as the desktop does (its layer drawn too).
    fn composed_over(ctx: &ApiContext, top: u32, behind: u32) -> Vec<u32> {
        let shared = ctx.shared.borrow();
        let size = shared.gdi.surfaces.get(&top).map(|s| (s.width, s.height)).unwrap();
        let mut screen = crate::win32::gfx::Surface::new(size.0, size.1, 24);
        screen.pixels.fill(behind);
        if let Some(shot) = crate::win32::gdi::compose_window(&shared, top, &mut screen, 0, 0, true) {
            shot.draw_on(&mut screen, 0, 0, &crate::win32::gfx::Region::empty());
        }
        screen.pixels
    }

    #[test]
    fn a_glass_popup_shows_what_is_behind_its_transparent_corners() {
        // Issue #288: Firefox's popups (the app menu, panels) extend the
        // DWM frame over their whole client area (margins -1, a sheet of
        // glass), paint it black, and the GPU process composes the
        // panel into a premultiplied DirectComposition swap chain on a
        // child compositor window. Its rounded corners and shadow margin
        // have alpha 0 (or a little): on Windows they show what is behind
        // the popup; OTW showed them black.
        let (browser, popup) = process_with_window("OTW_Popup_288", WS_POPUP, 0, "");
        let (gpu, compositor) = process_with_window("OTW_Compositor_288", WS_POPUP, 0, "");
        browser.shared.borrow_mut().x64 = true;
        let browser_pid = browser.shared.borrow().pid;
        let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(browser_pid));
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        let dwm = |m: &mut Sparse, margin: i32| {
            let _ = m.write_bytes(0x6100, &[margin.to_le_bytes(); 4].concat());
            crate::win32::nt6::display::call(&browser, m, "DwmExtendFrameIntoClientArea", &[u64::from(popup), 0x6100]).unwrap()
        };
        assert_eq!(dwm(&mut m, -1), 0, "S_OK");
        assert!(crate::win32::gdi::see_through(&browser.shared.borrow(), popup));
        assert!(browser.shared.borrow().gdi.surfaces[&popup].alpha, "its surface keeps alpha, as the DWM's redirection surface");
        assert_ne!(call(&browser, &mut m, "SetParent", &[compositor, popup]), 0);
        call(&browser, &mut m, "ShowWindow", &[popup, 4]);
        // WM_PAINT: black (COLOR_WINDOWTEXT + 1), alpha 0 as GDI draws.
        let hdc = call(&browser, &mut m, "GetDC", &[popup]);
        let _ = m.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
        call(&browser, &mut m, "FillRect", &[hdc, 0x6000, 9]);
        call(&browser, &mut m, "ReleaseDC", &[popup, hdc]);
        // The panel: the top row transparent (a corner), the second a
        // shadow at alpha 0x40, the rest an opaque light grey.
        let mut pixels = vec![0xFFF0_F0F0u32; 100];
        pixels[..10].fill(0);
        pixels[10..20].fill(0x4000_0000);
        let frame = crate::win32::embed::Frame { target: popup, source: compositor, x: 0, y: 0, width: 10, height: 10, pixels, alpha: true };
        crate::win32::embed::post(browser_pid, frame);
        crate::win32::xmsg::take(&browser);
        // Over a blue-grey page (0x20, 0x60, 0xA0).
        let shown = composed_over(&browser, popup, 0x2060A0);
        assert_eq!(shown[0], 0x2060A0, "the corner: what is behind");
        // The shadow: behind at (255 - 0x40) / 255: 0x18, 0x48, 0x78.
        assert_eq!(shown[10], 0x184878);
        assert_eq!(shown[99], 0xF0F0F0, "the panel");
        // No glass (margins 0): an opaque window again, its corner black.
        assert_eq!(dwm(&mut m, 0), 0);
        assert!(!browser.shared.borrow().gdi.surfaces[&popup].alpha);
        let shown = composed_over(&browser, popup, 0x2060A0);
        assert_eq!((shown[0], shown[99]), (0, 0xF0F0F0));
        end_process(&gpu);
        end_process(&browser);
    }

    #[test]
    fn layered_windows_blend_at_their_alpha_key_and_per_pixel_alpha() {
        // Issue #288: WS_EX_LAYERED windows. SetLayeredWindowAttributes:
        // the whole window at one alpha, one colour not shown at all.
        // UpdateLayeredWindow: a picture from a 32-bit DIB section with
        // an alpha per pixel (premultiplied, AC_SRC_ALPHA).
        let (ctx, hwnd) = process_with_window("OTW_Layered_288", WS_POPUP, 0, "");
        let pid = ctx.shared.borrow().pid;
        let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
        let api = |m: &mut Sparse, dll: &str, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, m, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        api(&mut m, "USER32.dll", "SetWindowLongW", &[hwnd, (-20i32) as u32, crate::win32::see_through::WS_EX_LAYERED]);
        api(&mut m, "USER32.dll", "ShowWindow", &[hwnd, 4]);
        // White, with one magenta pixel at (0, 0).
        let hdc = api(&mut m, "USER32.dll", "GetDC", &[hwnd]);
        let _ = m.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
        let white = api(&mut m, "GDI32.dll", "GetStockObject", &[0]);
        api(&mut m, "USER32.dll", "FillRect", &[hdc, 0x6000, white]);
        api(&mut m, "GDI32.dll", "SetPixel", &[hdc, 0, 0, 0x00FF_00FF]);
        api(&mut m, "USER32.dll", "ReleaseDC", &[hwnd, hdc]);
        assert_eq!(composed_over(&ctx, hwnd, 0)[..2], [0xFF00FF, 0xFFFFFF], "opaque until it asks");
        // LWA_ALPHA | LWA_COLORKEY: half, magenta not shown.
        assert_eq!(api(&mut m, "USER32.dll", "SetLayeredWindowAttributes", &[hwnd, 0x00FF_00FF, 128, 3]), 1);
        assert_eq!(api(&mut m, "USER32.dll", "GetLayeredWindowAttributes", &[hwnd, 0x6100, 0x6104, 0x6108]), 1);
        assert_eq!((m.read_u32(0x6100), m.read_bytes(0x6104, 1).unwrap()[0], m.read_u32(0x6108)), (Some(0x00FF_00FF), 128, Some(3)));
        assert_eq!(composed_over(&ctx, hwnd, 0x000010)[..2], [0x000010, 0x808088]);
        // UpdateLayeredWindow from a top-down 10x10 32-bit DIB section:
        // (0, 0) half-transparent red, (1, 0) opaque green, the rest
        // transparent.
        let header: Vec<u8> = [40u32, 10, (-10i32) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        let _ = m.write_bytes(0x7000, &header);
        let source = api(&mut m, "GDI32.dll", "CreateCompatibleDC", &[0]);
        let section = api(&mut m, "GDI32.dll", "CreateDIBSection", &[source, 0x7000, 0, 0x7100, 0, 0]);
        assert_ne!(section, 0);
        let bits = m.read_u32(0x7100).unwrap();
        let mut picture = vec![0u32; 100];
        picture[0] = 0x8080_0000;
        picture[1] = 0xFF00_FF00;
        let _ = m.write_bytes(bits, &picture.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>());
        api(&mut m, "GDI32.dll", "SelectObject", &[source, section]);
        // SIZE 10x10, source point (0, 0), BLENDFUNCTION {AC_SRC_OVER, 0,
        // 255, AC_SRC_ALPHA}, ULW_ALPHA.
        let _ = m.write_bytes(0x7200, &[10, 0, 0, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 1]);
        assert_eq!(api(&mut m, "USER32.dll", "UpdateLayeredWindow", &[hwnd, 0, 0, 0x7200, source, 0x7208, 0, 0x7210, 2]), 1);
        let shown = composed_over(&ctx, hwnd, 0x0000FF);
        // Red 0x80, and blue behind at 127/255.
        assert_eq!(shown[..3], [0x80007F, 0x00FF00, 0x0000FF]);
        // ULW_OPAQUE: the picture as it is.
        let _ = m.write_bytes(0x7210, &[0, 0, 255, 0]);
        api(&mut m, "USER32.dll", "UpdateLayeredWindow", &[hwnd, 0, 0, 0, 0, 0, 0, 0x7210, 4]);
        assert_eq!(composed_over(&ctx, hwnd, 0x0000FF)[..3], [0x800000, 0x00FF00, 0]);
        end_process(&ctx);
    }

    #[test]
    fn another_thread_presents_a_dib_section_into_a_window_with_bitblt() {
        // #462, #58: WPF draws a window's content on its render thread
        // (wpfgfx's software renderer), not the thread that made the
        // window, into a 32-bit DIB section whose fourth byte it leaves
        // 0, and presents it with GetDC and BitBlt (SRCCOPY). The window
        // then shows those pixels, opaque, and nothing of what is behind.
        let (ctx, hwnd) = process_with_window("OTW_Presented_462", WS_POPUP, 0, "");
        let pid = ctx.shared.borrow().pid;
        let mut ui = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
        let mut render = Sparse(Default::default(), crate::win32::tid::new_thread(pid));
        let api = |m: &mut Sparse, dll: &str, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, m, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        api(&mut ui, "USER32.dll", "ShowWindow", &[hwnd, 5]);
        let header: Vec<u8> = [40u32, 10, (-10i32) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        let _ = render.write_bytes(0x7000, &header);
        let source = api(&mut render, "GDI32.dll", "CreateCompatibleDC", &[0]);
        let section = api(&mut render, "GDI32.dll", "CreateDIBSection", &[source, 0x7000, 0, 0x7100, 0, 0]);
        assert_ne!(section, 0);
        let bits = render.read_u32(0x7100).unwrap();
        // A white canvas, a red rectangle's corner, a blue and a lime
        // pixel: 0x00RRGGBB, the fourth byte 0.
        let mut picture = vec![0x00FF_FFFFu32; 100];
        picture[0] = 0x00FF_0000;
        picture[1] = 0x0000_00FF;
        picture[12] = 0x0000_FF00;
        let _ = render.write_bytes(bits, &picture.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>());
        api(&mut render, "GDI32.dll", "SelectObject", &[source, section]);
        let hdc = api(&mut render, "USER32.dll", "GetDC", &[hwnd]);
        assert_ne!(hdc, 0, "a DC of another thread's window");
        assert_eq!(api(&mut render, "GDI32.dll", "BitBlt", &[hdc, 0, 0, 10, 10, source, 0, 0, 0x00CC_0020]), 1);
        assert_eq!(api(&mut render, "USER32.dll", "ReleaseDC", &[hwnd, hdc]), 1);
        let shown = composed_over(&ctx, hwnd, 0x008080);
        assert_eq!(shown, picture, "the section's pixels, none of the desktop behind");
        // The next frame over it: one pixel changed (the label's digit),
        // the rest as it was.
        picture[55] = 0;
        let _ = render.write_bytes(bits + 55 * 4, &[0, 0, 0, 0]);
        let hdc = api(&mut render, "USER32.dll", "GetDC", &[hwnd]);
        assert_eq!(api(&mut render, "GDI32.dll", "BitBlt", &[hdc, 5, 5, 1, 1, source, 5, 5, 0x00CC_0020]), 1);
        api(&mut render, "USER32.dll", "ReleaseDC", &[hwnd, hdc]);
        assert_eq!(composed_over(&ctx, hwnd, 0x008080), picture);
        end_process(&ctx);
    }

    #[test]
    fn a_popup_shown_without_activating_leaves_the_keys_with_the_window_under_it() {
        // #58: a WPF menu or drop-down (ILSpy's File menu) is a window of
        // its own, an owned WS_POPUP with WS_EX_NOACTIVATE that WPF shows
        // with SW_SHOWNA. The main window stays active and keeps the
        // focus, so Escape goes to it (WPF closes the menu from there).
        let (ctx, main) = process_with_window("OTW_MenuOwner_58", WS_POPUP, 0, "");
        let pid = ctx.shared.borrow().pid;
        let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
        let api = |m: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, m, "USER32.dll", &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        api(&mut m, "MoveWindow", &[main, 10, 10, 200, 100, 0]);
        api(&mut m, "ShowWindow", &[main, 5]);
        api(&mut m, "SetFocus", &[main]);
        assert_eq!((api(&mut m, "GetActiveWindow", &[]), api(&mut m, "GetFocus", &[])), (main, main));
        const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
        const WS_EX_TOOLWINDOW: u32 = 0x80;
        let params = CreateParams { ex_style: WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class: "OTW_MenuOwner_58".into(), style: WS_POPUP, parent: main, x: 15, y: 30, width: 60, height: 50, ..CreateParams::default() };
        let popup = create_window(&ctx, &mut m, params);
        assert_ne!(popup, 0);
        api(&mut m, "ShowWindow", &[popup, 8]);
        assert_eq!(api(&mut m, "IsWindowVisible", &[popup]), 1);
        assert_eq!((api(&mut m, "GetActiveWindow", &[]), api(&mut m, "GetFocus", &[])), (main, main), "SW_SHOWNA: still the main window's");
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.push_input(RawInput::Key { vk: 0x1B, down: true, ch: None, origin: None, given: None });
            shared.gui.push_input(RawInput::Key { vk: 0x1B, down: false, ch: None, origin: None, given: None });
        }
        // (The windows' WM_PAINT, never answered here, is left waiting.)
        let mut taken = Vec::new();
        for _ in 0..4 {
            let Some(message) = fetch_message(&ctx, &mut m, 0, WM_KEYDOWN, WM_KEYUP, true, false) else { break };
            taken.push((message.hwnd, message.message, message.wparam));
        }
        assert_eq!(taken, [(main, WM_KEYDOWN, 0x1B), (main, WM_KEYUP, 0x1B)]);
        end_process(&ctx);
    }

    #[test]
    fn the_mouse_goes_through_a_layered_window_where_it_shows_nothing() {
        // Issue #337: "the areas of the window that are color-keyed or
        // whose alpha value is zero will let the mouse messages through".
        // A layered window over another of the same program, both at
        // (100, 100), 10x10.
        let (ctx, back) = process_with_window("OTW_Holes_337", WS_POPUP, 0, "");
        let pid = ctx.shared.borrow().pid;
        let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
        let params = CreateParams { class: "OTW_Holes_337".into(), style: WS_POPUP, ex_style: crate::win32::see_through::WS_EX_LAYERED, width: 10, height: 10, ..CreateParams::default() };
        let front = create_window(&ctx, &mut m, params);
        let api = |m: &mut Sparse, dll: &str, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, m, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        for hwnd in [back, front] {
            // SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW
            api(&mut m, "USER32.dll", "SetWindowPos", &[hwnd, 0, 100, 100, 10, 10, 0x54]);
        }
        let at = |x: i32, y: i32| top_level_at(&ctx.shared.borrow().gui, x, y);
        let paint = |m: &mut Sparse, x: u32, colour: u32| {
            let hdc = api(m, "USER32.dll", "GetDC", &[front]);
            api(m, "GDI32.dll", "SetPixel", &[hdc, x, 0, colour]);
            api(m, "USER32.dll", "ReleaseDC", &[front, hdc]);
        };
        let hdc = api(&mut m, "USER32.dll", "GetDC", &[front]);
        let _ = m.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
        let white = api(&mut m, "GDI32.dll", "GetStockObject", &[0]);
        api(&mut m, "USER32.dll", "FillRect", &[hdc, 0x6000, white]);
        api(&mut m, "USER32.dll", "ReleaseDC", &[front, hdc]);
        paint(&mut m, 0, 0x00FF_00FF);
        assert_eq!(at(100, 100), Some(front), "not layered yet: hit everywhere");
        // Magenta is its colour key.
        api(&mut m, "USER32.dll", "SetLayeredWindowAttributes", &[front, 0x00FF_00FF, 255, 1]);
        assert_eq!(at(100, 100), Some(back), "the key: through to the window behind");
        assert_eq!(at(101, 100), Some(front));
        assert_eq!(api(&mut m, "USER32.dll", "WindowFromPoint", &[100, 100]), back);
        // It paints (1, 0) magenta too: found when it lets the DC go.
        paint(&mut m, 1, 0x00FF_00FF);
        assert_eq!(at(101, 100), Some(back));
        // The desktop's view between frames agrees.
        let view = crate::win32::published::View::of(&ctx.shared.borrow().gui, false);
        let through: Vec<bool> = view.through.iter().map(|t| t.at(1, 0)).collect();
        assert_eq!(through, [false, true], "the back window, the layered one");
        // WS_EX_TRANSPARENT: through everywhere.
        api(&mut m, "USER32.dll", "SetWindowLongW", &[front, (-20i32) as u32, crate::win32::see_through::WS_EX_LAYERED | crate::win32::see_through::WS_EX_TRANSPARENT]);
        assert_eq!(at(105, 105), Some(back));
        end_process(&ctx);
    }

    #[test]
    fn a_translucent_frame_from_another_process_goes_over_its_opaque_window() {
        // Issue #338: the DWM composes a child's DirectComposition visual
        // over its parent's own pixels, in any window: where the picture
        // has alpha 0 the parent's drawing shows, not black.
        let (browser, window) = process_with_window("OTW_Opaque_338", WS_POPUP, 0, "");
        let (gpu, compositor) = process_with_window("OTW_Compositor_338", WS_POPUP, 0, "");
        let pid = browser.shared.borrow().pid;
        let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
        let api = |m: &mut Sparse, dll: &str, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&browser, m, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        assert_ne!(api(&mut m, "USER32.dll", "SetParent", &[compositor, window]), 0);
        api(&mut m, "USER32.dll", "ShowWindow", &[window, 4]);
        let hdc = api(&mut m, "USER32.dll", "GetDC", &[window]);
        let _ = m.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
        let white = api(&mut m, "GDI32.dll", "GetStockObject", &[0]);
        api(&mut m, "USER32.dll", "FillRect", &[hdc, 0x6000, white]);
        api(&mut m, "USER32.dll", "ReleaseDC", &[window, hdc]);
        let post = |pixels: Vec<u32>| {
            let frame = crate::win32::embed::Frame { target: window, source: compositor, x: 0, y: 0, width: 10, height: 10, pixels, alpha: true };
            crate::win32::embed::post(pid, frame);
            crate::win32::xmsg::take(&browser);
        };
        // Transparent, half-transparent black, then opaque green.
        let mut pixels = vec![0xFF00_FF00u32; 100];
        pixels[0] = 0;
        pixels[1] = 0x8000_0000;
        post(pixels);
        let shown = composed_over(&browser, window, 0x2060A0);
        // (White at 127/255: 0x7F.)
        assert_eq!(shown[..3], [0xFF_FFFF, 0x7F_7F7F, 0x00_FF00], "the window's white under the picture, not black or what is behind");
        // All opaque: copied as before.
        post(vec![0xFF12_3456; 100]);
        assert!(!browser.shared.borrow().gdi.layers[&window].translucent);
        assert_eq!(composed_over(&browser, window, 0x2060A0)[0], 0x12_3456);
        end_process(&gpu);
        end_process(&browser);
    }

    #[test]
    fn positive_dwm_margins_make_bands_of_glass() {
        // Issue #338: margins of their own size extend the frame into the
        // client area in bands; a popup's band shows what is behind it.
        let (ctx, popup) = process_with_window("OTW_Bands_338", WS_POPUP, 0, "");
        ctx.shared.borrow_mut().x64 = true;
        let pid = ctx.shared.borrow().pid;
        let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
        // MARGINS: left 0, right 0, top 2, bottom 0.
        let _ = m.write_bytes(0x6100, &[0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(crate::win32::nt6::display::call(&ctx, &mut m, "DwmExtendFrameIntoClientArea", &[u64::from(popup), 0x6100]), Some(0));
        let glass = ctx.shared.borrow().gui.window(popup).unwrap().glass;
        assert_eq!(glass, Some(crate::win32::see_through::Glass::Margins { left: 0, right: 0, top: 2, bottom: 0 }));
        assert!(ctx.shared.borrow().gdi.surfaces[&popup].alpha);
        // GDI's black everywhere (alpha 0): the top two rows show what is
        // behind, the rest is black.
        dispatch(&ctx, &mut m, &ImportName::ByName("ShowWindow".into()), &[popup, 4], 0);
        let hdc = dispatch(&ctx, &mut m, &ImportName::ByName("GetDC".into()), &[popup], 0).unwrap().value;
        let _ = m.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
        dispatch(&ctx, &mut m, &ImportName::ByName("FillRect".into()), &[hdc, 0x6000, 9], 0);
        let shown = composed_over(&ctx, popup, 0x2060A0);
        assert_eq!((shown[0], shown[19], shown[20], shown[99]), (0x2060A0, 0x2060A0, 0, 0));
        end_process(&ctx);
    }

    #[test]
    fn find_window_finds_another_processs_top_level_window_by_its_class() {
        // Issue #120: a second firefox.exe looks for the running one's
        // remote window, a hidden WS_CAPTION top-level window of a class
        // named after the program and profile, with no title
        // (FindWindowW(class, NULL)), and sends it its command line in a
        // WM_COPYDATA. FindWindow looked only at the caller's own
        // windows: it found none, and Firefox said the running one was
        // not responding.
        let class = "Firefox_Test01_RemoteWindow";
        let (firefox, hwnd) = process_with_window(class, WS_CAPTION, 0, "");
        let firefox_pid = firefox.shared.borrow().pid;
        let second = another_process();
        assert_eq!(find_any_window(&second, 0, 0, Some(class), None), hwnd);
        assert_eq!(find_any_window(&second, 0, 0, Some(&class.to_ascii_lowercase()), None), hwnd, "class names are not case-sensitive");
        assert_eq!(find_any_window(&second, 0, 0, Some(class), Some("")), hwnd, "with its (empty) title");
        assert_eq!(find_any_window(&second, 0, 0, Some(class), Some("Mozilla Firefox")), 0, "the title must match too");
        assert_eq!(find_any_window(&second, 0, 0, Some("Firefox_Other_RemoteWindow"), None), 0, "another profile's");
        // It is that process's window: a message to it goes there.
        assert_eq!(crate::win32::xmsg::other_process(&second, hwnd), Some(firefox_pid));
        // FindWindowEx: not among another window's children, and none
        // after it.
        assert_eq!(find_any_window(&second, hwnd, 0, Some(class), None), 0);
        assert_eq!(find_any_window(&second, 0, hwnd, Some(class), None), 0);
        // Gone with its process.
        end_process(&firefox);
        assert_eq!(find_any_window(&second, 0, 0, Some(class), None), 0);
        end_process(&second);
    }

    #[test]
    fn set_foreground_window_follows_the_foreground_rules_and_flashes_when_refused() {
        // Issue #138: SetForegroundWindow was SetActiveWindow, and
        // GetForegroundWindow the caller's own active window.
        let _turn = crate::win32::foreground::TEST_FOREGROUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (front, front_hwnd) = process_with_window("OTW_Front_138", WS_POPUP | WS_VISIBLE, 0, "Front");
        let front_pid = front.shared.borrow().pid;
        // The user chose it: no other process may take the foreground on
        // its own while it runs.
        crate::win32::foreground::set_by_user(front_pid, front_hwnd);
        let (back, back_hwnd) = process_with_window("OTW_Back_138", WS_POPUP | WS_VISIBLE, 0, "Back");
        let back_pid = back.shared.borrow().pid;
        let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(back_pid));
        let foreground = || crate::win32::kobj::with(|k| k.foreground_window());
        // Shown in the background: its button flashes.
        assert!(back.shared.borrow().gui.flashing.contains(&back_hwnd));
        back.shared.borrow_mut().gui.flashing.clear();
        back.shared.borrow_mut().gui.active_hwnd = 0;
        // Refused: FALSE, not activated, the button flashes; the
        // foreground window is the other process's, whoever asks.
        assert!(!set_foreground_window(&back, &mut memory, back_hwnd));
        assert_eq!(back.shared.borrow().gui.active_hwnd, 0, "not activated");
        assert_eq!(back.shared.borrow().gui.flashing, [back_hwnd]);
        assert_eq!(foreground(), front_hwnd);
        // The foreground process lets it (AllowSetForegroundWindow): it
        // takes the foreground, and stops flashing.
        assert!(crate::win32::kobj::with(|k| k.allow_foreground(front_pid, back_pid)));
        assert!(set_foreground_window(&back, &mut memory, back_hwnd));
        assert_eq!(foreground(), back_hwnd);
        assert_eq!(back.shared.borrow().gui.active_hwnd, back_hwnd);
        assert!(back.shared.borrow().gui.flashing.is_empty());
        // Now the foreground process, it hands it to the other process's
        // window: that process's thread activates it.
        assert!(set_foreground_window(&back, &mut memory, front_hwnd));
        assert_eq!(foreground(), front_hwnd);
        assert!(crate::win32::xmsg::take(&front));
        assert_eq!(front.shared.borrow().gui.pending_activate, Some(front_hwnd));
        // It gave the foreground away: in the background again, it may
        // not take it back.
        assert!(!set_foreground_window(&back, &mut memory, back_hwnd));
        assert_eq!(foreground(), front_hwnd);
        // Not a window: FALSE.
        assert!(!set_foreground_window(&back, &mut memory, 0x1234_5678));
        end_process(&back);
        end_process(&front);
    }

    #[test]
    fn a_window_of_another_process_flashes_when_its_set_foreground_window_is_refused() {
        let (owner, hwnd) = process_with_window("OTW_Flash_138", WS_POPUP, 0, "Flash");
        let pid = owner.shared.borrow().pid;
        let asker = another_process();
        let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(asker.shared.borrow().pid));
        crate::win32::xmsg::activate_in(&asker, &mut memory, pid, hwnd, false);
        assert!(crate::win32::xmsg::take(&owner));
        assert_eq!(owner.shared.borrow().gui.flashing, [hwnd]);
        assert_eq!(owner.shared.borrow().gui.pending_activate, None);
        crate::win32::xmsg::activate_in(&asker, &mut memory, pid, hwnd, true);
        assert!(crate::win32::xmsg::take(&owner));
        assert_eq!(owner.shared.borrow().gui.pending_activate, Some(hwnd));
        end_process(&owner);
        end_process(&asker);
    }

    #[test]
    fn flash_window_lights_the_taskbar_button_until_stopped_or_activated() {
        let (ctx, hwnd) = process_with_window("OTW_FlashWindow_138", WS_POPUP, 0, "Flash");
        ctx.shared.borrow_mut().gui.active_hwnd = 0;
        assert_eq!(flash_window(&ctx, hwnd, true), 0, "was not active");
        assert_eq!(ctx.shared.borrow().gui.flashing, [hwnd]);
        assert_eq!(flash_window(&ctx, hwnd, false), 0);
        assert!(ctx.shared.borrow().gui.flashing.is_empty(), "FLASHW_STOP");
        flash_window(&ctx, hwnd, true);
        // The window in use does not flash.
        ctx.shared.borrow_mut().gui.active_hwnd = hwnd;
        assert_eq!(flash_window(&ctx, hwnd, true), 1);
        assert!(ctx.shared.borrow().gui.flashing.is_empty());
        end_process(&ctx);
    }

    #[test]
    fn find_window_prefers_the_callers_own_window_and_forgets_destroyed_ones() {
        let class = "OTW_Shared_Class_120";
        let (first, theirs) = process_with_window(class, WS_POPUP, 0, "Theirs");
        let (mine_ctx, mine) = process_with_window(class, WS_POPUP, 0, "Mine");
        assert_eq!(find_any_window(&mine_ctx, 0, 0, Some(class), None), mine, "its own window first");
        assert_eq!(find_any_window(&mine_ctx, 0, mine, Some(class), None), theirs, "then the other process's");
        assert_eq!(find_any_window(&first, 0, 0, Some(class), Some("Mine")), mine);
        destroy_window_record(&mine_ctx, mine);
        assert_eq!(find_any_window(&first, 0, 0, Some(class), Some("Mine")), 0, "destroyed");
        end_process(&first);
        end_process(&mine_ctx);
    }

    #[test]
    fn find_window_passes_over_message_only_windows_and_findwindowex_hwnd_message_finds_them() {
        let class = "OTW_MessageOnly_120";
        let (owner, hwnd) = process_with_window(class, 0, HWND_MESSAGE, "");
        let asker = another_process();
        assert_eq!(find_any_window(&asker, 0, 0, Some(class), None), 0, "FindWindow does not see message-only windows");
        assert_eq!(find_any_window(&asker, HWND_MESSAGE, 0, Some(class), None), hwnd);
        end_process(&owner);
        end_process(&asker);
    }

    #[test]
    fn another_process_finds_a_window_by_the_title_it_was_given_later() {
        let class = "OTW_Retitled_120";
        let (owner, hwnd) = process_with_window(class, WS_POPUP, 0, "Before #120");
        let asker = another_process();
        assert_eq!(find_any_window(&asker, 0, 0, None, Some("Before #120")), hwnd);
        let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(owner.shared.borrow().pid));
        memory.write_bytes(0x5000, b"After #120\0").unwrap();
        def_window_proc(&owner, &mut memory, hwnd, WM_SETTEXT, 0, 0x5000);
        assert_eq!(owner.shared.borrow().gui.window(hwnd).map(|w| w.title.clone()), Some("After #120".into()));
        assert_eq!(find_any_window(&asker, 0, 0, None, Some("Before #120")), 0);
        assert_eq!(find_any_window(&asker, 0, 0, None, Some("After #120")), hwnd);
        end_process(&owner);
        end_process(&asker);
    }

    #[test]
    fn a_message_posted_from_another_process_lands_in_the_queue() {
        use crate::win32::xmsg::{self, Kind};
        let (receiver, sender, hwnd) = two_processes();
        let owner = receiver.shared.borrow().pid;
        let mut memory = Sparse(Default::default(), 1);
        xmsg::post(&sender, &mut memory, Some(owner), Kind::Posted, false, [hwnd, 0x8005, 1, 2]).unwrap();
        assert!(xmsg::take(&receiver));
        let shared = receiver.shared.borrow();
        assert_eq!(shared.gui.posted.back().map(|m| (m.hwnd, m.message, m.wparam, m.lparam)), Some((hwnd, 0x8005, 1, 2)));
        // A pointer cannot be posted to another process.
        drop(shared);
        assert_eq!(xmsg::post(&sender, &mut memory, Some(owner), Kind::Posted, false, [hwnd, xmsg::WM_COPYDATA, 0, 0x1000]), Err(xmsg::ERROR_MESSAGE_SYNC_ONLY));
        // One that arrives after its window was destroyed goes with the
        // window (#445): no thread of the receiver gets it.
        receiver.shared.borrow_mut().gui.posted.clear();
        xmsg::post(&sender, &mut memory, Some(owner), Kind::Posted, false, [hwnd, 0x8006, 1, 2]).unwrap();
        receiver.shared.borrow_mut().gui.windows.retain(|w| w.hwnd != hwnd);
        xmsg::take(&receiver);
        assert!(receiver.shared.borrow().gui.posted.is_empty());
    }

    #[test]
    fn nothing_is_sent_to_a_process_that_ended() {
        use crate::win32::xmsg::{self, Sent};
        let (receiver, sender, hwnd) = two_processes();
        let owner = receiver.shared.borrow().pid;
        crate::win32::kobj::with(|k| k.end(owner, 0));
        let mut memory = Sparse(Default::default(), 1);
        assert_eq!(xmsg::send(&sender, &mut memory, owner, false, [hwnd, PBM_GETPOS, 0, 0], None), Sent::NoWindow);
        assert_eq!(window_owner(&sender, hwnd), (0, 0), "IsWindow is false");
    }

    #[test]
    fn a_screen_change_refits_maximized_windows_thread_by_thread() {
        let ctx = with_progress_bar(0x300, 2);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.screen = (1024, 768);
            shared.gui.windows[0].maximized = true;
            let other = GuestWindow { hwnd: 0x400, thread: 3, class: "msctls_progress32".into(), wndproc: PROGRESS_PROC, width: 50, height: 16, extra: vec![0; 16], ..Default::default() };
            let child = GuestWindow { hwnd: 0x500, thread: 2, parent: 0x300, style: WS_CHILD, class: "msctls_progress32".into(), wndproc: PROGRESS_PROC, extra: vec![0; 16], ..Default::default() };
            shared.gui.windows.push(other);
            shared.gui.windows.push(child);
            screen_changed(&mut shared.gui, 1280, 1024);
            assert_eq!(shared.gui.screen, (1280, 1024));
            // Top-level windows only are told.
            assert_eq!(shared.gui.display_pending, vec![0x300, 0x400]);
            // The same size again changes nothing.
            shared.gui.display_pending.clear();
            screen_changed(&mut shared.gui, 1280, 1024);
            assert!(shared.gui.display_pending.is_empty());
            screen_changed(&mut shared.gui, 1024, 768);
            screen_changed(&mut shared.gui, 1280, 1024);
        }
        // Thread 2 hears of it for its own window: maximized, it fills the
        // new work area; thread 3's waits for thread 3.
        let mut memory = Sparse(Default::default(), 2);
        display_changed(&ctx, &mut memory);
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(0x300).unwrap();
        let frame = frame_width(window.style, 0);
        assert_eq!((window.x, window.y, window.width, window.height), (-frame, -frame, 1280 + 2 * frame, 1024 - TASKBAR_HEIGHT + 2 * frame));
        assert_eq!(shared.gui.display_pending, vec![0x400]);
        assert_eq!(shared.gui.window(0x400).unwrap().width, 50, "not maximized: left as it is");
    }

    #[test]
    fn thirty_two_bit_programs_reach_the_display_modes() {
        use crate::kernel::pe::ImportName;
        use crate::win32::adapter::{tests::install_memory, Mode, Takes};
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        install_memory(Takes::Now, Mode::new(1024, 768));
        let mut memory = Sparse(Default::default(), 1);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value);
        // DEVMODEA: dmSize at 36, the fields at 40, the size at 108 and 112.
        memory.write_bytes(0x1000 + 36, &156u16.to_le_bytes());
        assert_eq!(call(&mut memory, "EnumDisplaySettingsA", &[0, 2, 0x1000]), Some(1));
        assert_eq!(memory.read_bytes(0x1000 + 108, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())), Some(1280));
        assert_eq!(call(&mut memory, "EnumDisplaySettingsA", &[0, 3, 0x1000]), Some(0));
        memory.write_u32(0x1000 + 40, 0x18_0000);
        memory.write_u32(0x1000 + 108, 800);
        memory.write_u32(0x1000 + 112, 600);
        assert_eq!(call(&mut memory, "ChangeDisplaySettingsA", &[0x1000, 0]), Some(0));
        assert_eq!(ctx.shared.borrow().gui.screen, (800, 600));
        assert_eq!(call(&mut memory, "GetSystemMetrics", &[0]), Some(800));
    }

    #[test]
    fn a_cursor_the_program_makes_shows_its_own_image() {
        // #666: Qt draws the dragged picture into the drag cursors it
        // makes (CreateIconIndirect of a 32-bit bitmap with alpha) and
        // sets them in GiveFeedback: the desktop draws that image.
        use crate::kernel::pe::ImportName;
        let ctx = ApiContext::default();
        let mut memory = Sparse(Default::default(), 1);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        let mut colour = gfx::Surface::new(2, 2, 32);
        colour.alpha = true;
        colour.pixels.copy_from_slice(&[0xFF11_2233, 0, 0x8040_2000, 0xFF00_0000]);
        let colour = crate::win32::gdi::insert_bitmap(&ctx, colour);
        let mask = crate::win32::gdi::insert_bitmap(&ctx, gfx::Surface::new(2, 2, 1));
        // ICONINFO { fIcon FALSE, hot spot (1, 0), mask, colour }.
        for (at, value) in [(0, 0), (4, 1), (8, 0), (12, mask), (16, colour)] {
            memory.write_u32(0x600 + at, value);
        }
        let cursor = call(&mut memory, "CreateIconIndirect", &[0x600]);
        assert_ne!(cursor, 0);
        call(&mut memory, "SetCursor", &[cursor]);
        let pointer = ctx.shared.borrow().gui.shown.pointer();
        let image = pointer.image.expect("its image");
        assert_eq!((image.width, image.height, image.hot), (2, 2, (1, 0)));
        assert_eq!(image.pixels, [0xFF11_2233, 0, 0x807F_3F00, 0xFF00_0000]);
        // A system cursor set again: no image; destroyed, none to set.
        call(&mut memory, "SetCursor", &[crate::win32::cursor::Shape::Hand.handle()]);
        assert!(ctx.shared.borrow().gui.shown.pointer().image.is_none());
        call(&mut memory, "DestroyCursor", &[cursor]);
        call(&mut memory, "SetCursor", &[cursor]);
        assert!(ctx.shared.borrow().gui.shown.pointer().image.is_none());
    }

    #[test]
    fn system_cursors_load_as_shared_handles_and_set_cursor_swaps_them() {
        use crate::kernel::pe::ImportName;
        use crate::win32::cursor::{Shape, IDC_ARROW, IDC_SIZENESW, IDC_SIZENS, IDC_SIZEWE};
        let ctx = ApiContext::default();
        let mut memory = Sparse(Default::default(), 1);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        let we = call(&mut memory, "LoadCursorA", &[0, IDC_SIZEWE]);
        assert_eq!(Shape::of_handle(we), Shape::SizeWe);
        assert_eq!(call(&mut memory, "LoadCursorA", &[0, IDC_SIZEWE]), we, "one handle each");
        assert_eq!(Shape::of_handle(call(&mut memory, "LoadCursorA", &[0, IDC_SIZENESW])), Shape::SizeNesw);
        // LoadImage(IMAGE_CURSOR, LR_SHARED) of an OCR_ number: the same.
        assert_eq!(call(&mut memory, "LoadImageA", &[0, IDC_SIZENS, 2, 0, 0, 0x8000]), Shape::SizeNs.handle());
        // SetCursor returns the cursor before; GetCursor the one now.
        assert_eq!(call(&mut memory, "GetCursor", &[]), call(&mut memory, "LoadCursorA", &[0, IDC_ARROW]));
        assert_eq!(call(&mut memory, "SetCursor", &[we]), Shape::Arrow.handle());
        assert_eq!(call(&mut memory, "GetCursor", &[]), we);
        assert_eq!(call(&mut memory, "SetCursor", &[0]), we);
        assert_eq!(crate::win32::cursor::program_shape(&ctx.shared.borrow()), Shape::Hidden);
        // GetCursorInfo: hidden, then showing, with the handle and where
        // the pointer is.
        ctx.shared.borrow_mut().gui.cursor = (12, 34);
        assert_eq!(call(&mut memory, "GetCursorInfo", &[0x500]), 1);
        assert_eq!(memory.read_u32(0x504), Some(0), "not showing");
        call(&mut memory, "SetCursor", &[we]);
        call(&mut memory, "GetCursorInfo", &[0x500]);
        assert_eq!([memory.read_u32(0x504), memory.read_u32(0x508), memory.read_u32(0x50C), memory.read_u32(0x510)], [Some(1), Some(we), Some(12), Some(34)]);
    }

    /// A 2 x 2 cursor DIB, 32 bits with alpha: top row red and
    /// see-through, bottom row blue and green (rows bottom-up).
    fn cursor_dib() -> Vec<u8> {
        let mut dib = Vec::new();
        for value in [40u32, 2, 4] {
            dib.extend_from_slice(&value.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&[0; 24]);
        for bgra in [[0xFF, 0, 0, 0xFF], [0, 0xFF, 0, 0xFF], [0, 0, 0xFF, 0xFF], [0, 0, 0, 0]] {
            dib.extend_from_slice(&bgra);
        }
        dib.extend_from_slice(&[0; 8]);
        dib
    }

    #[test]
    fn a_program_s_own_cursors_show_their_image() {
        // #709: cursors of a program's resources (LoadCursor, LoadImage
        // IMAGE_CURSOR) and CreateCursor's show their own image and hot
        // spot, set or as a window class's cursor, not the arrow.
        use crate::kernel::pe::ImportName;
        use crate::win32::cursor::Shape;
        use crate::win32::GuestClass;
        let ctx = ApiContext::default();
        let mut memory = Sparse(Default::default(), 1);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        // RT_CURSOR 5: its hot spot (1, 0), then the DIB; RT_GROUP_CURSOR
        // 101 names it (width 2, height 4: twice, as the format has it).
        let mut cursor = vec![1, 0, 0, 0];
        cursor.extend(cursor_dib());
        let mut group = vec![0, 0, 2, 0, 1, 0];
        for value in [2u16, 4, 1, 32] {
            group.extend_from_slice(&value.to_le_bytes());
        }
        group.extend_from_slice(&(cursor.len() as u32).to_le_bytes());
        group.extend_from_slice(&5u16.to_le_bytes());
        let file = crate::kernel::resources::testing::image_with(false, &[(1, 5, cursor), (12, 101, group)]);
        // Mapped: the headers, then its one section at RVA 0x1000.
        const MODULE: u32 = 0x40_0000;
        memory.write_bytes(MODULE, &file[..0x200]);
        memory.write_bytes(MODULE + 0x1000, &file[0x200..]);
        let loaded = call(&mut memory, "LoadCursorA", &[MODULE, 101]);
        let image = cursor_image(&ctx, loaded).expect("its image");
        assert_eq!((image.width, image.height, image.hot), (2, 2, (1, 0)));
        assert_eq!(image.pixels, [0xFFFF_0000, 0, 0xFF00_00FF, 0xFF00_FF00]);
        call(&mut memory, "SetCursor", &[loaded]);
        assert_eq!(ctx.shared.borrow().gui.shown.pointer().image.as_deref(), Some(&*image));
        // LoadImage(IMAGE_CURSOR) of the resource: the same image.
        let image_handle = call(&mut memory, "LoadImageA", &[MODULE, 101, 2, 0, 0, 0]);
        assert_eq!(cursor_image(&ctx, image_handle).as_deref(), Some(&*image));
        // A name the module has no cursor of: a handle as before, the arrow.
        let missing = call(&mut memory, "LoadCursorA", &[MODULE, 102]);
        assert_ne!(missing, 0);
        assert!(cursor_image(&ctx, missing).is_none());
        // The system's cursors stay the shared handles.
        assert_eq!(call(&mut memory, "LoadCursorA", &[0, crate::win32::cursor::IDC_ARROW]), Shape::Arrow.handle());
        // CreateCursor: 16 x 2, monochrome planes of a WORD a row. Row 0:
        // pixel 0 black (AND 0, XOR 0), 1 white (0/1), the rest
        // see-through (1/0); row 1: pixel 0 inverted (1/1), shown black.
        memory.write_bytes(0x700, &[0x3F, 0xFF, 0xFF, 0xFF]);
        memory.write_bytes(0x710, &[0x40, 0x00, 0x80, 0x00]);
        let created = call(&mut memory, "CreateCursor", &[MODULE, 3, 1, 16, 2, 0x700, 0x710]);
        let image = cursor_image(&ctx, created).expect("CreateCursor's image");
        assert_eq!((image.width, image.height, image.hot), (16, 2, (3, 1)));
        assert_eq!(&image.pixels[..3], [0xFF00_0000, 0xFFFF_FFFF, 0]);
        assert_eq!(&image.pixels[16..18], [0xFF00_0000, 0]);
        assert_eq!(call(&mut memory, "CreateCursor", &[MODULE, 0, 0, 0, 2, 0x700, 0x710]), 0, "no size");
        // A window class's cursor shows its image over the client area.
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.classes.push(GuestClass { name: "Pencil".into(), cursor: loaded, ..Default::default() });
            shared.gui.windows.push(GuestWindow { hwnd: 0x300, class: "Pencil".into(), width: 300, height: 200, ..Default::default() });
        }
        call(&mut memory, "SetCursor", &[Shape::Hand.handle()]);
        assert_eq!(def_window_proc(&ctx, &mut memory, 0x300, WM_SETCURSOR, 0x300, make_long(HTCLIENT, WM_MOUSEMOVE as i32)), 1);
        let pointer = ctx.shared.borrow().gui.shown.pointer();
        assert_eq!(pointer.image.map(|i| i.hot), Some((1, 0)));
    }

    #[test]
    fn a_cursor_file_loads_with_its_image() {
        // #709: LoadCursorFromFile and LoadImage(IMAGE_CURSOR,
        // LR_LOADFROMFILE) of a .cur file.
        use crate::kernel::pe::ImportName;
        let root = crate::win32::crt::TestDir::drive("cursor-file");
        let ctx = ApiContext::default();
        let dib = cursor_dib();
        let mut file = vec![0, 0, 2, 0, 1, 0, 2, 2, 0, 0, 1, 0, 0, 0];
        file.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        file.extend_from_slice(&22u32.to_le_bytes());
        file.extend(dib);
        std::fs::write(root.join("pen.cur"), &file).unwrap();
        let mut memory = Sparse(Default::default(), 1);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        memory.write_bytes(0x800, b"C:\\pen.cur\0");
        let loaded = call(&mut memory, "LoadCursorFromFileA", &[0x800]);
        assert_eq!(cursor_image(&ctx, loaded).map(|i| (i.width, i.hot)), Some((2, (1, 0))));
        let image = call(&mut memory, "LoadImageA", &[0, 0x800, 2, 0, 0, 0x10]);
        assert_eq!(cursor_image(&ctx, image).map(|i| i.pixels.clone()), Some(vec![0xFFFF_0000, 0, 0xFF00_00FF, 0xFF00_FF00]));
        memory.write_bytes(0x900, b"C:\\none.cur\0");
        assert_eq!(call(&mut memory, "LoadCursorFromFileA", &[0x900]), 0);
    }

    #[test]
    fn def_window_proc_sets_the_resize_cursor_a_border_hit_code_names() {
        use crate::win32::cursor::Shape;
        use crate::win32::GuestClass;
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.classes.push(GuestClass { name: "Frame".into(), cursor: Shape::Cross.handle(), ..Default::default() });
            shared.gui.classes.push(GuestClass { name: "Bare".into(), ..Default::default() });
            shared.gui.windows.push(GuestWindow { hwnd: 0x300, class: "Frame".into(), style: WS_THICKFRAME, width: 300, height: 200, ..Default::default() });
            shared.gui.windows.push(GuestWindow { hwnd: 0x400, class: "Bare".into(), width: 300, height: 200, ..Default::default() });
        }
        let mut memory = Sparse(Default::default(), 1);
        let shape = || Shape::of_handle(ctx.shared.borrow().gui.shown.cursor_handle());
        for (hit, expected) in [
            (HTLEFT, Shape::SizeWe),
            (HTRIGHT, Shape::SizeWe),
            (HTTOP, Shape::SizeNs),
            (HTBOTTOM, Shape::SizeNs),
            (HTTOPLEFT, Shape::SizeNwse),
            (HTBOTTOMRIGHT, Shape::SizeNwse),
            (HTTOPRIGHT, Shape::SizeNesw),
            (HTBOTTOMLEFT, Shape::SizeNesw),
            (HTCAPTION, Shape::Arrow),
            (HTCLIENT, Shape::Cross),
        ] {
            let set = def_window_proc(&ctx, &mut memory, 0x300, WM_SETCURSOR, 0x300, make_long(hit, WM_MOUSEMOVE as i32));
            assert_eq!(set, 1, "{hit}");
            assert_eq!(shape(), expected, "{hit}");
        }
        // A class without a cursor leaves it to the program: unchanged,
        // and FALSE.
        assert_eq!(def_window_proc(&ctx, &mut memory, 0x400, WM_SETCURSOR, 0x400, make_long(HTCLIENT, WM_MOUSEMOVE as i32)), 0);
        assert_eq!(shape(), Shape::Cross);
    }

    #[test]
    fn edit_controls_show_the_i_beam_and_other_controls_the_arrow() {
        use crate::win32::cursor::Shape;
        let ctx = ApiContext::default();
        ensure_builtin_classes(&ctx);
        let gui = &ctx.shared.borrow().gui;
        assert_eq!(Shape::of_handle(find_class(gui, "Edit").unwrap().cursor), Shape::IBeam);
        assert_eq!(Shape::of_handle(find_class(gui, "Button").unwrap().cursor), Shape::Arrow);
    }

    #[test]
    fn a_sizable_frame_reports_its_edges_and_corners() {
        let window = GuestWindow { style: WS_THICKFRAME | WS_CAPTION, width: 300, height: 200, ..Default::default() };
        let frame = frame_width(window.style, 0);
        assert_eq!(nc_hit_test(&window, 0, 100), HTLEFT);
        assert_eq!(nc_hit_test(&window, 299, 100), HTRIGHT);
        assert_eq!(nc_hit_test(&window, 150, 0), HTTOP);
        assert_eq!(nc_hit_test(&window, 150, 199), HTBOTTOM);
        assert_eq!(nc_hit_test(&window, 0, 0), HTTOPLEFT);
        assert_eq!(nc_hit_test(&window, 299, 0), HTTOPRIGHT);
        assert_eq!(nc_hit_test(&window, 0, 199), HTBOTTOMLEFT);
        assert_eq!(nc_hit_test(&window, 299, 199), HTBOTTOMRIGHT);
        assert_eq!(nc_hit_test(&window, 150, frame + 5), HTCAPTION);
        // Maximized: the caption takes its frame (#896: off the screen
        // there, at -8,-8).
        let maximized = GuestWindow { maximized: true, ..window };
        assert_eq!((nc_hit_test(&maximized, 0, 10), nc_hit_test(&maximized, 150, 0)), (HTCAPTION, HTCAPTION));
    }

    #[test]
    fn programs_set_and_read_the_desktop_wallpaper() {
        use crate::kernel::pe::ImportName;
        use crate::win32::wallpaper::{self, Wallpaper};
        let root = crate::win32::crt::TestDir::drive("spi-wallpaper").kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        let picture = std::fs::read(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("binaries/test-images/base420.jpg")).unwrap();
        std::fs::write(root.join("lake.jpg"), picture).unwrap();
        std::fs::write(root.join("notes.txt"), b"text").unwrap();
        let ctx = ApiContext::default();
        let mut memory = Sparse(Default::default(), 1);
        let call = |memory: &mut Sparse, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName("SystemParametersInfoA".into()), args, 0).map(|o| o.value).unwrap();
        let read = |memory: &mut Sparse| String::from_utf8(read_cstr(memory, 0x3000)).unwrap();
        // The shell shows the default; a program asks.
        wallpaper::publish(Some(Wallpaper::default()));
        memory.write_bytes(0x3000, &[0xAA; 8]);
        assert_eq!(call(&mut memory, &[SPI_GETDESKWALLPAPER, 260, 0x3000, 0]), 1);
        assert_eq!(read(&mut memory), "", "no picture");
        // SPI_SETDESKWALLPAPER with SPIF_UPDATEINIFILE | SPIF_SENDCHANGE.
        memory.write_bytes(0x2000, b"C:\\lake.jpg\0");
        assert_eq!(call(&mut memory, &[SPI_SETDESKWALLPAPER, 0, 0x2000, 3]), 1);
        assert_eq!(read_cstr(&mut memory, 0x2000), b"C:\\lake.jpg", "the program's string is left as it is");
        let (asked, keep, _) = wallpaper::requested_since(0).expect("the shell is told");
        assert_eq!((asked.image.as_str(), keep), ("C:\\lake.jpg", true));
        assert_eq!(call(&mut memory, &[SPI_GETDESKWALLPAPER, 260, 0x3000, 0]), 1);
        assert_eq!(read(&mut memory), "C:\\lake.jpg");
        // A small buffer gets what fits.
        assert_eq!(call(&mut memory, &[SPI_GETDESKWALLPAPER, 4, 0x3000, 0]), 1);
        assert_eq!(read(&mut memory), "C:\\");
        // Kept in the user's registry.
        assert_eq!(registry_query_desktop("Wallpaper"), Some(b"C:\\lake.jpg".to_vec()));
        // Not there, or not a picture: FALSE, ERROR_FILE_NOT_FOUND.
        memory.write_bytes(0x2000, b"C:\\gone.jpg\0");
        assert_eq!(call(&mut memory, &[SPI_SETDESKWALLPAPER, 0, 0x2000, 1]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 2);
        memory.write_bytes(0x2000, b"C:\\notes.txt\0");
        assert_eq!(call(&mut memory, &[SPI_SETDESKWALLPAPER, 0, 0x2000, 1]), 0);
        // "" removes the picture; without SPIF_UPDATEINIFILE nothing is kept.
        memory.write_bytes(0x2000, b"\0");
        assert_eq!(call(&mut memory, &[SPI_SETDESKWALLPAPER, 0, 0x2000, 0]), 1);
        assert_eq!(wallpaper::current().unwrap().image, "");
        assert_eq!(registry_query_desktop("Wallpaper"), Some(b"C:\\lake.jpg".to_vec()));
        // SETWALLPAPER_DEFAULT (-1): the user's kept one again.
        assert_eq!(call(&mut memory, &[SPI_SETDESKWALLPAPER, 0, u32::MAX, 0]), 1);
        assert_eq!(wallpaper::current().unwrap().image, "C:\\lake.jpg");
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    fn registry_query_desktop(value: &str) -> Option<Vec<u8>> {
        crate::win32::registry::query("HKEY_USERS\\.DEFAULT\\Control Panel\\Desktop", value).map(|(_, data)| data)
    }

    #[test]
    fn wsprintf_reads_more_than_six_values() {
        use crate::kernel::pe::ImportName;
        let ctx = ApiContext::default();
        let mut memory = Sparse(Default::default(), 1);
        memory.write_bytes(0x2000, b"%d %d %d %d %d %d %d %dx%d\0");
        let mut args = vec![0x3000, 0x2000];
        args.extend(1..=9);
        args.resize(2 + WSPRINTF_VALUES, 0);
        let out = dispatch(&ctx, &mut memory, &ImportName::ByName("wsprintfA".into()), &args, 0).unwrap();
        assert_eq!(out.arg_count, 0, "the caller pops its arguments");
        assert_eq!(memory.read_bytes(0x3000, 18).unwrap(), b"1 2 3 4 5 6 7 8x9\0");
    }

    #[test]
    fn messages_to_own_windows_are_delivered_at_once() {
        let ctx = with_progress_bar(0x300, 1);
        let mut memory = Sparse(Default::default(), 1);
        assert_eq!(send_across_threads(&ctx, &mut memory, false, &[0x300, PBM_SETPOS, 5, 0]), None);
        // Windows of any thread, and broadcasts, too.
        ctx.shared.borrow_mut().gui.windows[0].thread = 0;
        memory.1 = 2;
        assert_eq!(send_across_threads(&ctx, &mut memory, false, &[0x300, PBM_SETPOS, 5, 0]), None);
        assert_eq!(send_across_threads(&ctx, &mut memory, false, &[0xFFFF, PBM_SETPOS, 5, 0]), None);
        assert!(ctx.shared.borrow().gui.sent.is_empty());
    }

    #[test]
    fn the_window_thread_delivers_what_others_send() {
        let ctx = with_progress_bar(0x300, 2);
        ctx.shared.borrow_mut().gui.sent.push(sent(3, 0x300, PBM_SETPOS, 40));
        {
            let shared = ctx.shared.borrow();
            assert!(messages_for(&shared.gui, 0, 2), "the window's thread is told");
            assert!(!messages_for(&shared.gui, 0, 3), "the sender is not");
        }
        // Not by another thread.
        let mut memory = Sparse(Default::default(), 3);
        assert!(!deliver_sent(&ctx, &mut memory));
        // By the window's own: the procedure ran there, the sender has the
        // result.
        memory.1 = 2;
        assert!(deliver_sent(&ctx, &mut memory));
        assert_eq!(progress_pos(&ctx, &mut memory), 40);
        let entry = ctx.shared.borrow().gui.sent[0];
        assert!(entry.taken);
        assert_eq!(entry.result, Some(0), "PBM_SETPOS answers the old position");
        assert!(!messages_for(&ctx.shared.borrow().gui, 0, 2));
        assert!(!deliver_sent(&ctx, &mut memory), "each is delivered once");
    }

    fn progress_pos(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        crate::win32::controls::progress_proc(ctx, memory, 0x300, PBM_GETPOS, 0, 0)
    }

    #[test]
    fn the_sender_takes_its_answer_when_the_call_is_made_again() {
        let ctx = with_progress_bar(0x300, 2);
        let mut answered = sent(3, 0x300, PBM_SETPOS, 40);
        answered.taken = true;
        answered.result = Some(7);
        ctx.shared.borrow_mut().gui.sent.push(answered);
        let mut memory = Sparse(Default::default(), 3);
        assert_eq!(send_across_threads(&ctx, &mut memory, false, &[0x300, PBM_SETPOS, 40, 0]), Some(7));
        assert!(ctx.shared.borrow().gui.sent.is_empty());
    }

    /// A 64-bit program's threads, one on the CPU at a time (`thread`):
    /// a thread that waits comes off it (the call is made again when it
    /// is back), and each call into the program is noted with the thread
    /// it ran on: a window procedure's four arguments, or a hook's code,
    /// wParam and the wParam and lParam of the structure it was handed.
    struct Threads64 {
        memory: crate::win32::nt6::testing::Sparse,
        thread: u32,
        calls: Vec<(u32, u32, Vec<u64>)>,
    }

    const USER_MESSAGE: u32 = 0x400;
    const PROC_2: u32 = 0x0040_2000;
    const PROC_3: u32 = 0x0040_3000;
    const CWP_HOOK: u32 = 0x0040_4000;
    const RET_HOOK: u32 = 0x0040_5000;
    /// What PROC_2 answers: a value that does not fit 32 bits.
    const ANSWER_2: u64 = 0x0000_7FF6_0000_0042;

    impl GuestMemory for Threads64 {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
        fn suspend_thread(&mut self) -> bool {
            true
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            self.call_guest_wide(func as u32, args)
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            let noted = match func {
                CWP_HOOK | RET_HOOK => {
                    let layout = if func == CWP_HOOK { crate::win32::x64::CWPSTRUCT } else { crate::win32::x64::CWPRETSTRUCT };
                    let first = usize::from(func == RET_HOOK);
                    let view = crate::win32::x64::View::new(self, &layout, args[2] as u32);
                    vec![args[0], args[1], view.get(self, first + 1), view.get(self, first)]
                }
                _ => args.to_vec(),
            };
            self.calls.push((self.thread, func, noted));
            Some(match func {
                PROC_2 => ANSWER_2,
                PROC_3 => 7,
                _ => 0,
            })
        }
    }

    /// #839: a 64-bit program's SendMessage to a window of another thread
    /// was carried out by the sender, on its own thread (so the window's
    /// thread's WH_CALLWNDPROC hooks never ran: WCTOMB.EXE's
    /// cwp-other-thread lines, 0 calls where Windows made 1, oracle run
    /// 50309333321). As on Windows and in a 32-bit program, the sender
    /// waits, the window's thread calls the procedure and its hooks
    /// (wParam 1) when it next looks for messages, a message sent back to
    /// the waiting sender meanwhile is carried out by it, and the
    /// parameters and the result cross whole.
    #[test]
    fn a_64_bit_programs_message_to_another_threads_window_runs_on_that_thread() {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            for (hwnd, thread, wndproc) in [(0x300, 2, PROC_2), (0x400, 3, PROC_3)] {
                shared.gui.windows.push(GuestWindow { hwnd, thread, wndproc, ..Default::default() });
            }
            for (handle, kind, proc_va) in [(0x51, WH_CALLWNDPROC, CWP_HOOK), (0x52, WH_CALLWNDPROCRET, RET_HOOK)] {
                shared.gui.hooks.push(crate::win32::GuestHook { handle, kind, proc_va, thread: 2, owner: 2 });
            }
        }
        let mut threads = Threads64 { memory: crate::win32::nt6::testing::Sparse::new(8), thread: 3, calls: Vec::new() };
        const MESSAGE: u32 = USER_MESSAGE + 9;
        const W: u64 = 0x0000_0001_0000_0005;
        const L: u64 = 0x0000_7FF6_1234_5678;
        let send = |threads: &mut Threads64, hwnd: u32, message: u32, wparam: u64, lparam: u64| {
            let whole = [u64::from(hwnd), u64::from(message), wparam, lparam];
            crate::win32::x64::with_whole(&ctx, &whole, || {
                let narrow = [hwnd, message, wparam as u32, lparam as u32];
                crate::win32::dispatch_with_memory(&ctx, threads, "USER32.dll", ImportName::named("SendMessageW"), &narrow, 0).map(|o| o.value)
            })
        };
        // Thread 3 sends to thread 2's window: nothing is called; it waits
        // off the CPU, and thread 2 has a message to look for.
        assert_eq!(send(&mut threads, 0x300, MESSAGE, W, L), Some(0));
        assert!(threads.calls.is_empty(), "the sender calls nothing: {:x?}", threads.calls);
        assert!(messages_for(&ctx.shared.borrow().gui, 0, 2));
        // Thread 2 sends one back. A sender carries out what was sent to
        // it first: thread 3's message runs on thread 2, between thread
        // 2's hooks (wParam 1: another thread's), whole. Then it waits.
        threads.thread = 2;
        assert_eq!(send(&mut threads, 0x400, MESSAGE + 1, 1, 2), Some(0));
        assert_eq!(
            threads.calls,
            [
                (2, CWP_HOOK, vec![0, 1, W, L]),
                (2, PROC_2, vec![0x300, u64::from(MESSAGE), W, L]),
                (2, RET_HOOK, vec![0, 1, W, L]),
            ]
        );
        threads.calls.clear();
        // Thread 3's call made again: still in its SendMessage, it
        // carries out the one sent back, on thread 3 (no hook of thread
        // 2's), and has its own answer, whole.
        threads.thread = 3;
        assert_eq!(send(&mut threads, 0x300, MESSAGE, W, L), Some(ANSWER_2 as u32));
        assert_eq!(crate::win32::x64::result_whole(&ctx, ANSWER_2 as u32), ANSWER_2);
        assert_eq!(threads.calls, [(3, PROC_3, vec![0x400, u64::from(MESSAGE + 1), 1, 2])]);
        threads.calls.clear();
        // Thread 2's call made again: its answer.
        threads.thread = 2;
        assert_eq!(send(&mut threads, 0x400, MESSAGE + 1, 1, 2), Some(7));
        assert!(threads.calls.is_empty());
        assert!(ctx.shared.borrow().gui.sent.is_empty());
        threads.thread = 3;
        // A window of its own: at once, with no hook of thread 2's.
        assert_eq!(send(&mut threads, 0x400, MESSAGE, 0, 0), Some(7));
        assert_eq!(threads.calls, [(3, PROC_3, vec![0x400, u64::from(MESSAGE), 0, 0])]);
    }

    /// #839: SendMessageCallback and SendMessageTimeout of a 64-bit
    /// program go to the window's thread too; SendMessageTimeout's result
    /// is a DWORD_PTR, written whole.
    #[test]
    fn a_64_bit_programs_callback_and_timeout_sends_run_on_the_windows_thread() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x300, thread: 2, wndproc: PROC_2, ..Default::default() });
        let mut threads = Threads64 { memory: crate::win32::nt6::testing::Sparse::new(8), thread: 3, calls: Vec::new() };
        assert_eq!(send_message_callback(&ctx, &mut threads, true, &[0x300, USER_MESSAGE, 1, 2, SEND_CALLBACK, 0x77]), 1);
        assert!(threads.calls.is_empty(), "not by the sender");
        threads.thread = 2;
        assert!(deliver_sent(&ctx, &mut threads));
        assert_eq!(threads.calls, [(2, PROC_2, vec![0x300, u64::from(USER_MESSAGE), 1, 2])]);
        threads.calls.clear();
        // The sender is called back with the whole result when it looks.
        threads.thread = 3;
        assert!(send_callbacks(&ctx, &mut threads));
        assert_eq!(threads.calls, [(3, SEND_CALLBACK, vec![0x300, u64::from(USER_MESSAGE), 0x77, ANSWER_2])]);
        threads.calls.clear();
        // SendMessageTimeout(window, message, wParam, lParam, flags, ms, &result).
        const RESULT: u32 = 0x9000;
        let _ = threads.write_bytes(RESULT, &[0xEE; 8]);
        let timeout = |threads: &mut Threads64| {
            let args = [0x300, USER_MESSAGE + 1, 3, 4, 0, 1000, RESULT];
            crate::win32::dispatch_with_memory(&ctx, threads, "USER32.dll", ImportName::named("SendMessageTimeoutW"), &args, 0).map(|o| o.value)
        };
        timeout(&mut threads);
        assert!(threads.calls.is_empty(), "not by the sender");
        threads.thread = 2;
        assert!(deliver_sent(&ctx, &mut threads));
        assert_eq!(threads.calls, [(2, PROC_2, vec![0x300, u64::from(USER_MESSAGE + 1), 3, 4])]);
        threads.thread = 3;
        assert_eq!(timeout(&mut threads), Some(1));
        assert_eq!(threads.read_bytes(RESULT, 8).unwrap(), ANSWER_2.to_le_bytes());
    }

    /// #835: which module handles SetWindowsHookEx takes, as
    /// scripts/windows-oracle/hookmod.c measured with a hook DLL on
    /// Windows Server 2025 (10.0.26100.34034, windows-oracle runs
    /// 50318464717 and 50319092095, 64-bit and 32-bit the same, the EXE
    /// with relocations and at a fixed base the same), each kind from
    /// WH_MSGFILTER to WH_MOUSE_LL but the journal ones, in its lines'
    /// order. OTW made a hook for every thread with the program's own EXE
    /// as its module, and with any number as its module.
    #[test]
    fn set_windows_hook_ex_takes_the_modules_windows_takes() {
        const KINDS: [i32; 13] = [-1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14];
        const EXE: u32 = 0x0040_0000;
        const HOOK_DLL: u32 = 0x1000_0000;
        const USER32: u32 = 0xBFF6_0000;
        const BOGUS: u32 = 0x1234_0000;
        const PROC: u32 = 0x0040_1000;
        const NO_THREAD: u32 = 0x7FFF_FFF0;
        let ctx = ApiContext { image_base: EXE, ..ApiContext::default() };
        for (name, image_base) in [("HOOKMOD.EXE", EXE), ("HOOKDLL.DLL", HOOK_DLL)] {
            ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: name.into(), image_base, size: 0x1000, ..Default::default() });
        }
        crate::win32::sync::new_thread_handle(&ctx, 2);
        let errors = |module: u32, thread: u32, proc: u32| -> Vec<u32> { KINDS.iter().map(|&kind| hook_refused(&ctx, kind, proc, module, thread, 1).unwrap_or(0)).collect() };
        let needs_module = [[1428; 11].as_slice(), &[0, 0]].concat();
        let thread_only = [0, 0, 0, 0, 0, 1429, 0, 0, 0, 0, 0, 1429, 1429];
        // Every thread: no module and the program's own EXE alike (only
        // the low-level kinds); any loaded DLL, each kind.
        assert_eq!(errors(0, 0, PROC), needs_module, "every-thread module=none");
        assert_eq!(errors(EXE, 0, PROC), needs_module, "every-thread module=exe");
        assert_eq!(errors(HOOK_DLL, 0, PROC), [0; 13], "every-thread module=dll");
        assert_eq!(errors(USER32, 0, PROC), [0; 13], "every-thread module=user32");
        // One thread, this or another: any module or none.
        for thread in [1, 2] {
            for module in [0, EXE, HOOK_DLL, USER32] {
                assert_eq!(errors(module, thread, PROC), thread_only, "thread {thread} module {module:#x}");
            }
        }
        // No module at that handle: ERROR_MOD_NOT_FOUND, before all else.
        for (thread, proc) in [(0, PROC), (1, PROC), (2, PROC), (NO_THREAD, PROC), (0, 0), (1, 0)] {
            assert_eq!(errors(BOGUS, thread, proc), [126; 13], "module=bogus thread {thread:#x} proc {proc:#x}");
        }
        assert_eq!(hook_refused(&ctx, 100, 0, BOGUS, NO_THREAD, 1), Some(126));
        // A thread there is not: ERROR_INVALID_PARAMETER, with a procedure
        // or none.
        for (module, proc) in [(0, PROC), (EXE, PROC), (HOOK_DLL, PROC), (0, 0)] {
            assert_eq!(errors(module, NO_THREAD, proc), [87; 13], "no-such-thread module {module:#x}");
        }
        // No procedure: ERROR_INVALID_FILTER_PROC, before the kind's own.
        for (module, thread) in [(HOOK_DLL, 0), (0, 0), (EXE, 0), (0, 1)] {
            assert_eq!(errors(module, thread, 0), [1427; 13], "proc=null module {module:#x} thread {thread}");
        }
        // Kinds there are not: ERROR_INVALID_HOOK_FILTER; 8 is taken.
        for kind in [-2, 15, 100] {
            assert_eq!(hook_refused(&ctx, kind, PROC, 0, 1, 1), Some(1426), "kind {kind}");
            assert_eq!(hook_refused(&ctx, kind, PROC, HOOK_DLL, 0, 1), Some(1426), "kind {kind}");
        }
        assert_eq!(hook_refused(&ctx, 8, PROC, 0, 1, 1), None);
        assert_eq!(hook_refused(&ctx, 8, PROC, HOOK_DLL, 0, 1), None);
        // Through SetWindowsHookExA: no hook, and the error.
        let mut memory = Sparse(Default::default(), 1);
        let mut set = |module: u32| {
            ctx.shared.borrow_mut().last_error = 0;
            let hook = dispatch(&ctx, &mut memory, &ImportName::ByName("SetWindowsHookExA".into()), &[WH_CBT as u32, PROC, module, 0], 0).unwrap().value;
            (hook != 0, ctx.shared.borrow().last_error)
        };
        assert_eq!(set(EXE), (false, 1428));
        assert_eq!(set(BOGUS), (false, 126));
        assert_eq!(set(HOOK_DLL), (true, 0));
        assert_eq!(ctx.shared.borrow().gui.hooks.len(), 1);
    }

    #[test]
    fn messages_to_windows_of_ended_threads_are_delivered_at_once() {
        let ctx = with_progress_bar(0x300, 2);
        crate::win32::sync::new_thread_handle(&ctx, 2);
        crate::win32::sync::thread_exited(&ctx, 2, 0);
        let mut memory = Sparse(Default::default(), 3);
        assert_eq!(send_across_threads(&ctx, &mut memory, false, &[0x300, PBM_SETPOS, 5, 0]), None);
    }

    #[test]
    fn windows_are_found_among_a_parents_children() {
        let mut gui = SharedState::default().gui;
        let window = |hwnd, parent, class: &str, title: &str| GuestWindow {
            hwnd,
            parent,
            class: class.into(),
            title: title.into(),
            style: if parent == 0 { 0 } else { WS_CHILD },
            ..Default::default()
        };
        // Bottom to top: a wizard, its button, its page, a second page.
        gui.windows = vec![
            window(0x10, 0, "#32770", "Setup"),
            window(0x30, 0x10, "#32770", ""),
            window(0x20, 0x10, "Button", "Next"),
            window(0x40, 0x10, "#32770", "Two"),
        ];
        assert_eq!(find_window(&gui, 0x10, 0, Some("#32770"), None), 0x40);
        assert_eq!(find_window(&gui, 0x10, 0x40, Some("#32770"), None), 0x30);
        assert_eq!(find_window(&gui, 0x10, 0x30, Some("#32770"), None), 0);
        assert_eq!(find_window(&gui, 0x10, 0, Some("button"), Some("Next")), 0x20);
        assert_eq!(find_window(&gui, 0, 0, Some("#32770"), None), 0x10);
        assert_eq!(find_window(&gui, 0, 0, None, Some("Two")), 0);
        assert_eq!(find_window(&gui, 0x10, 0x99, None, None), 0);
    }

    #[test]
    fn siblings_paint_from_the_top_down_after_their_parent() {
        let mut gui = SharedState::default().gui;
        let child = |hwnd, parent| GuestWindow { hwnd, parent, style: WS_CHILD, ..Default::default() };
        // The window list runs from the bottom of the z-order up; a child
        // made later goes to the bottom of its siblings.
        gui.windows = vec![child(0x30, 0x10), child(0x20, 0x10), child(0x21, 0x20), GuestWindow { hwnd: 0x10, ..Default::default() }];
        assert_eq!(paint_order(&gui), vec![0x10, 0x20, 0x21, 0x30]);
    }

    /// #740: IrfanView's Open dialog template, a child dialog covering
    /// the whole file dialog below its standard controls. With
    /// WS_CLIPSIBLINGS the template's own controls do not paint over the
    /// standard ones above it either: a child draws inside its parent's
    /// visible region, as on Windows.
    #[test]
    fn a_child_of_a_clipsiblings_window_does_not_paint_over_its_parents_siblings_above() {
        let mut gui = SharedState::default().gui;
        let window = |hwnd, parent, style, (x, y, width, height)| GuestWindow { hwnd, parent, style, x, y, width, height, visible: true, ..Default::default() };
        gui.windows = vec![
            // The template (bottom), and its stc32 static over its top.
            window(0x20, 0x10, WS_CHILD | WS_CLIPSIBLINGS, (0, 0, 200, 200)),
            window(0x21, 0x20, WS_CHILD, (0, 0, 200, 100)),
            // A standard control above the template.
            window(0x30, 0x10, WS_CHILD, (10, 10, 50, 20)),
            window(0x10, 0, WS_POPUP, (0, 0, 200, 200)),
        ];
        for hwnd in [0x20, 0x21] {
            let (_, _, _, clip) = dc_geometry(&gui, hwnd, true).unwrap();
            assert!(!clip.contains(20, 15), "{hwnd:#x} paints over the control above its parent");
            assert!(clip.contains(5, 5) && clip.contains(100, 50));
        }
        // Without WS_CLIPSIBLINGS, as before.
        gui.windows[0].style = WS_CHILD;
        let (_, _, _, clip) = dc_geometry(&gui, 0x21, true).unwrap();
        assert!(clip.contains(20, 15));
    }

    #[test]
    fn taskbar_buttons_are_titled_top_level_windows_and_bring_theirs_back() {
        let mut gui = GuiState::default();
        let window = |hwnd: u32, title: &str| GuestWindow { hwnd, title: title.into(), visible: true, ..Default::default() };
        gui.windows = vec![
            window(0x10, "Untitled - Notepad"),
            window(0x20, ""),
            GuestWindow { parent: 0x10, ..window(0x30, "Edit") },
            GuestWindow { visible: false, ..window(0x40, "Hidden") },
            GuestWindow { minimized: true, ..window(0x50, "Find") },
        ];
        let buttons: Vec<u32> = taskbar_windows(&gui).map(|w| w.hwnd).collect();
        assert_eq!(buttons, [0x10, 0x50], "a minimized window keeps its button");
        // Clicking one: the program's thread restores and activates it.
        activate_from_taskbar(&mut gui, 0x50);
        assert_eq!(gui.pending_activate, Some(0x50));
        gui.pending_activate = None;
        activate_from_taskbar(&mut gui, 0x99);
        assert_eq!(gui.pending_activate, None, "a window gone meanwhile");
    }

    #[test]
    fn an_installer_that_re_ran_itself_elevated_has_one_button() {
        // Issue #100, Firefox's stub installer (NSIS with the UAC plug-in),
        // as OTW's window trace showed it. The unelevated outer copy keeps
        // an IPC window off screen and, while it waits, a full-screen
        // layered tool window titled with its file name; the elevated
        // inner copy has the wizard and, at the end, a message box it owns.
        let window = |hwnd: u32, class: &str, title: &str, ex_style: u32, owner: u32| GuestWindow { hwnd, class: class.into(), title: title.into(), visible: true, ex_style, owner, ..Default::default() };
        let mut outer = GuiState::default();
        outer.windows = vec![
            GuestWindow { visible: false, ..window(0x50_1000, "NSISUACIPC", "", WS_EX_TOOLWINDOW, 0) },
            window(0x50_1002, "Button", "setup-stub.exe", 0x8_00A0, 0),
        ];
        let mut inner = GuiState::default();
        inner.windows = vec![window(0x60_1000, "#32770", "Firefox Installer", 0, 0), window(0x60_1016, "#32770", "Firefox Installer", WS_EX_DLGMODALFRAME, 0x60_1000)];
        let buttons: Vec<u32> = taskbar_windows(&outer).chain(taskbar_windows(&inner)).map(|w| w.hwnd).collect();
        assert_eq!(buttons, [0x60_1000], "one button: the wizard's");
        // WS_EX_APPWINDOW gives an owned or tool window its button.
        inner.windows[1].ex_style |= WS_EX_APPWINDOW;
        outer.windows[1].ex_style |= WS_EX_APPWINDOW;
        assert_eq!(taskbar_windows(&inner).count(), 2);
        assert_eq!(taskbar_windows(&outer).count(), 1);
    }

    /// Memory of a program on the desktop (a host is there), noting how
    /// often it waited for input.
    struct OnDesktop {
        memory: crate::win32::nt6::testing::Sparse,
        waits: u32,
    }

    impl GuestMemory for OnDesktop {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn has_host(&self) -> bool {
            true
        }
        fn pump(&mut self, _block: bool) {
            self.waits += 1;
            assert!(self.waits < 100, "waited for input that will not come");
        }
    }

    #[test]
    fn the_wheel_goes_to_the_window_under_the_pointer() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let window = GuestWindow { hwnd: 0x10, visible: true, x: 100, y: 100, width: 300, height: 200, ..Default::default() };
        ctx.shared.borrow_mut().gui.windows.push(window);
        // A notch towards the user, Shift held (on the keyboard: the flags
        // tell of the keys as the wheel turned).
        ctx.shared.borrow_mut().gui.async_keys[0x10] = 0x80;
        assert!(route_input(&ctx, &mut memory, RawInput::Wheel { x: 150, y: 160, delta: -WHEEL_DELTA, horizontal: false }));
        let message = ctx.shared.borrow_mut().gui.queue.pop_back().unwrap();
        assert_eq!((message.hwnd, message.message), (0x10, WM_MOUSEWHEEL));
        assert_eq!(message.wparam, 0xFF88_0004, "-120 in the high word, MK_SHIFT in the low");
        assert_eq!(message.lparam, make_long(150, 160), "screen coordinates");
        // Two notches to the right.
        assert!(route_input(&ctx, &mut memory, RawInput::Wheel { x: 150, y: 160, delta: 2 * WHEEL_DELTA, horizontal: true }));
        let message = ctx.shared.borrow_mut().gui.queue.pop_back().unwrap();
        assert_eq!((message.message, message.wparam >> 16), (WM_MOUSEHWHEEL, 240));
        // Over no window, or a disabled one: nobody's.
        assert!(!route_input(&ctx, &mut memory, RawInput::Wheel { x: 10, y: 10, delta: WHEEL_DELTA, horizontal: false }));
        ctx.shared.borrow_mut().gui.windows[0].disabled = true;
        assert!(!route_input(&ctx, &mut memory, RawInput::Wheel { x: 150, y: 160, delta: WHEEL_DELTA, horizontal: false }));
        assert!(ctx.shared.borrow().gui.queue.is_empty());
    }

    #[test]
    fn the_lock_keys_toggle_bits_are_the_sessions() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        assert_eq!(call("GetKeyState", &[0x14]), 0);
        set_lock_toggles(true, false, true);
        assert_eq!(call("GetKeyState", &[0x14]), 1, "VK_CAPITAL toggled");
        assert_eq!(call("GetKeyState", &[0x90]), 0);
        assert_eq!(call("GetKeyState", &[0x91]), 1);
        assert_eq!(call("GetAsyncKeyState", &[0x14]), 0, "not held");
        assert_eq!(call("GetKeyboardState", &[0x2000]), 1);
        set_lock_toggles(false, false, false);
        let keys = memory.read_bytes(0x2000, 256).unwrap();
        assert_eq!((keys[0x14], keys[0x90], keys[0x91]), (1, 0, 1));
        assert_eq!(key_state(&[0x80; 256], 0x14), 0x80, "held, not toggled");
        assert_eq!(key_state(&[0x81; 256], 0x41), 0x81, "other keys as they are");
    }

    /// A process with top-level popup windows (no frame: all client)
    /// handled by DefWindowProc, `hwnd` at (x, y) `width` by `height`,
    /// later ones on top; the first one active.
    fn windows_at(tops: &[(u32, i32, i32, i32, i32)]) -> ApiContext {
        let ctx = ApiContext { procs: std::rc::Rc::new([(0x7000, "DefWindowProcA".to_string())].into_iter().collect()), ..ApiContext::default() };
        for &(hwnd, x, y, width, height) in tops {
            let window = GuestWindow { hwnd, visible: true, style: WS_POPUP, wndproc: 0x7000, x, y, width, height, ..Default::default() };
            ctx.shared.borrow_mut().gui.windows.push(window);
        }
        ctx.shared.borrow_mut().gui.active_hwnd = tops[0].0;
        ctx
    }

    #[test]
    fn after_a_middle_click_the_wheel_goes_to_the_window_under_the_pointer() {
        // #53, as Firefox takes a middle click on a link (seen in QEMU
        // with a PS/2 wheel mouse): it captures the mouse on any press
        // and releases it on a button-up whose wParam has no button down
        // (MK_LBUTTON, MK_RBUTTON, MK_MBUTTON); the new tab opens in the
        // background, and the notches after it scroll the page.
        let ctx = windows_at(&[(0x10, 100, 100, 300, 200), (0x20, 600, 100, 100, 100)]);
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        let take = || ctx.shared.borrow_mut().gui.queue.pop_back().map(|m| (m.hwnd, m.message, m.wparam));
        assert!(route_input(&ctx, &mut memory, RawInput::Button { x: 150, y: 160, button: 2, down: true }));
        assert_eq!(take(), Some((0x10, 0x0207, 0x10)), "WM_MBUTTONDOWN with MK_MBUTTON");
        call(&mut memory, "SetCapture", &[0x10]);
        assert!(route_input(&ctx, &mut memory, RawInput::Button { x: 150, y: 160, button: 2, down: false }));
        assert_eq!(take(), Some((0x10, 0x0208, 0)), "WM_MBUTTONUP with no button down: Firefox lets the capture go");
        call(&mut memory, "ReleaseCapture", &[]);
        assert_eq!(call(&mut memory, "GetCapture", &[]), 0);
        for delta in [-WHEEL_DELTA, -WHEEL_DELTA, WHEEL_DELTA] {
            assert!(route_input(&ctx, &mut memory, RawInput::Wheel { x: 150, y: 160, delta, horizontal: false }));
            assert_eq!(take(), Some((0x10, WM_MOUSEWHEEL, (delta as i16 as u16 as u32) << 16)), "no MK_MBUTTON left in the flags");
        }
        assert_eq!(take(), None);
    }

    #[test]
    fn a_click_and_then_space_reach_a_window_that_draws_its_own_button() {
        // #58: a WPF window is one window (HwndWrapper) with no child
        // windows; WPF finds its Button itself from the client point of
        // WM_LBUTTONDOWN, captures the mouse, and runs Click on the
        // WM_LBUTTONUP, asking GetKeyState(VK_LBUTTON) which buttons are
        // down as it takes each. Then Space, to the window with the focus,
        // presses the focused Button again. The window at (40, 40), its
        // button's middle at (104, 222) on the screen.
        let ctx = windows_at(&[(0x1008, 40, 40, 400, 260)]);
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x1008;
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        let mut take = |memory: &mut crate::win32::nt6::testing::Sparse| {
            let m = fetch_message(&ctx, memory, 0, 0, 0, true, false).map(|m| (m.hwnd, m.message, m.wparam, m.lparam));
            let held = call(memory, "GetKeyState", &[0x01]) & 0x8000 != 0;
            (m, held)
        };
        assert!(route_input(&ctx, &mut memory, RawInput::Button { x: 104, y: 222, button: 0, down: true }));
        assert_eq!(take(&mut memory), (Some((0x1008, 0x0201, 0x01, make_long(64, 182))), true), "WM_LBUTTONDOWN, MK_LBUTTON, at the client point; the button down");
        call(&mut memory, "SetCapture", &[0x1008]);
        assert!(route_input(&ctx, &mut memory, RawInput::Button { x: 104, y: 222, button: 0, down: false }));
        assert_eq!(take(&mut memory), (Some((0x1008, 0x0202, 0, make_long(64, 182))), false), "WM_LBUTTONUP with no button down; the button up");
        assert_eq!(call(&mut memory, "ReleaseCapture", &[]), 1);
        assert_eq!(call(&mut memory, "GetCapture", &[]), 0);
        for down in [true, false] {
            assert!(route_input(&ctx, &mut memory, RawInput::Key { vk: 0x20, down, ch: down.then_some(0x20), origin: None, given: None }));
        }
        let keys: Vec<(u32, u32, u32)> = std::iter::from_fn(|| fetch_message(&ctx, &mut memory, 0, 0, 0, true, false)).map(|m| (m.hwnd, m.message, m.wparam)).collect();
        assert_eq!(keys, [(0x1008, WM_KEYDOWN, 0x20), (0x1008, WM_KEYUP, 0x20)], "Space to the window with the focus");
    }

    #[test]
    fn a_click_into_the_active_focused_window_changes_no_win32_focus_or_activation() {
        // #467: WPF keeps its element focus apart from Win32's. The click
        // on a row of ILSpy's assembly tree reaches its one HWND (the
        // window active and focused since it was shown) as WM_LBUTTONDOWN
        // and its WM_MOUSEACTIVATE (which Windows sends the active window
        // too, #882): no WM_KILLFOCUS/WM_SETFOCUS (which
        // would run WPF's focus restoring, HwndKeyboardInputProvider's
        // OnSetFocus). Each Focus() of a WPF element then asks
        // GetFocus, SetFocus(itself), GetFocus: SetFocus of the window
        // that already has the focus sends nothing and answers it, and
        // GetFocus still names it, so WPF's AcquireFocus succeeds. That
        // the first click there only activates the pane is ILSpy's own
        // doing (AssemblyListPane focuses itself when its pane becomes
        // active with nothing selected), as on Windows.
        let ctx = windows_at(&[(0x1008, 10, 10, 750, 550)]);
        let mut program = Program::default();
        ctx.shared.borrow_mut().gui.windows[0].wndproc = PROGRAM_PROC;
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x1008;
        assert!(route_input(&ctx, &mut program, RawInput::Button { x: 100, y: 207, button: 0, down: true }));
        let sent: Vec<u32> = program.sent.iter().map(|&(_, message, _, _)| message).collect();
        for message in [WM_ACTIVATE, WM_NCACTIVATE, WM_KILLFOCUS, WM_SETFOCUS, WM_WINDOWPOSCHANGING, WM_WINDOWPOSCHANGED] {
            assert!(!sent.contains(&message), "{message:#x} sent: {sent:x?}");
        }
        let messages: Vec<u32> = take_all(&ctx, &mut program).iter().map(|&(_, message, _, _)| message).collect();
        assert!(messages.contains(&WM_LBUTTONDOWN), "{messages:x?}");
        program.sent.clear();
        let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut program, &ImportName::ByName(name.into()), args, 0).unwrap().value;
        for _ in 0..2 {
            assert_eq!(call("GetFocus", &[]), 0x1008);
            assert_eq!(call("SetFocus", &[0x1008]), 0x1008, "the window that had it");
            assert_eq!(call("GetFocus", &[]), 0x1008);
            assert_eq!(call("GetActiveWindow", &[]), 0x1008);
        }
        assert_eq!(program.sent, [], "nothing sent to the window");
    }

    #[test]
    fn scripted_keys_after_a_click_are_key_messages_and_translate_gives_their_characters() {
        // #58: the WPF program's script clicks into its text box (WPF
        // moves its own element focus; the one HWND keeps Win32's), types
        // a, b and c, and closes the window with Escape; ILSpy's moves in
        // its tree with Down and Right. Each key is WM_KEYDOWN and
        // WM_KEYUP to the window with the focus; a letter's WM_CHAR comes
        // only once TranslateMessage is given its WM_KEYDOWN (WPF's
        // dispatcher loop does that), next in the queue, before the
        // key-up. Escape as the script types it (`k 27`, no character)
        // and the arrows are keys alone.
        let ctx = windows_at(&[(0x1008, 40, 40, 400, 260)]);
        ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().gui.focus_hwnd = 0x1008;
        ctx.shared.borrow_mut().gui.script = Some(["m 354 224", "d", "u", "k 65 a", "k 66 b", "k 67 c", "k 40", "k 39", "k 27"].map(String::from).into());
        for _ in 0..9 {
            assert!(feed_script(&ctx));
        }
        assert_eq!(ctx.shared.borrow().gui.script.as_ref().map(|s| s.len()), Some(0), "the whole script fed");
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        const MSG: u32 = 0x2000;
        let mut taken = Vec::new();
        while let Some(m) = fetch_message(&ctx, &mut memory, 0, 0, 0, true, false) {
            if ![WM_LBUTTONDOWN, WM_LBUTTONUP, WM_KEYDOWN, WM_KEYUP, WM_CHAR].contains(&m.message) {
                continue;
            }
            let mut translated = None;
            if m.message == WM_KEYDOWN {
                write_message(&ctx, &mut memory, MSG, m);
                translated = Some(dispatch(&ctx, &mut memory, &ImportName::ByName("TranslateMessage".into()), &[MSG], 0).unwrap().value);
            }
            let lparam = if matches!(m.message, WM_LBUTTONDOWN | WM_LBUTTONUP) { m.lparam } else { 0 };
            taken.push((m.hwnd, m.message, m.wparam, lparam, translated));
            assert!(taken.len() < 40, "{taken:x?}");
        }
        let at = make_long(314, 184);
        let key = |vk: u32, ch: Option<char>| {
            let mut messages = vec![(0x1008, WM_KEYDOWN, vk, 0, Some(ch.is_some() as u32))];
            messages.extend(ch.map(|c| (0x1008, WM_CHAR, c as u32, 0, None)));
            messages.push((0x1008, WM_KEYUP, vk, 0, None));
            messages
        };
        let mut expected = vec![(0x1008, WM_LBUTTONDOWN, 0x01, at, None), (0x1008, WM_LBUTTONUP, 0, at, None)];
        for (vk, ch) in [(0x41, Some('a')), (0x42, Some('b')), (0x43, Some('c')), (0x28, None), (0x27, None), (0x1B, None)] {
            expected.extend(key(vk, ch));
        }
        assert_eq!(taken, expected, "(window, message, wParam, a click's lParam, TranslateMessage's answer)");
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, 0x1008, "the focus where it was");
    }

    /// #998: the window with the mouse captured does not take the wheel
    /// turned over another window (Windows, user940.c `994`, run
    /// 50504955567; the whole section in `movesize_tests`).
    #[test]
    fn the_wheel_goes_to_the_window_under_the_pointer_whoever_has_the_mouse_captured() {
        let ctx = windows_at(&[(0x10, 100, 100, 300, 200), (0x20, 600, 100, 100, 100)]);
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
        let wheel_to = |memory: &mut crate::win32::nt6::testing::Sparse| {
            assert!(route_input(&ctx, memory, RawInput::Wheel { x: 150, y: 160, delta: -WHEEL_DELTA, horizontal: false }));
            ctx.shared.borrow_mut().gui.queue.pop_back().map(|m| m.hwnd)
        };
        call(&mut memory, "SetCapture", &[0x20]);
        assert_eq!(wheel_to(&mut memory), Some(0x10), "the window under the pointer's, not the captured one's");
        assert!(!route_input(&ctx, &mut memory, RawInput::Wheel { x: 900, y: 600, delta: -WHEEL_DELTA, horizontal: false }), "over no window: none, the capture's neither");
        call(&mut memory, "ReleaseCapture", &[]);
        assert_eq!(wheel_to(&mut memory), Some(0x10));
    }

    #[test]
    fn the_wheel_goes_to_a_popup_under_the_pointer_and_past_it_once_hidden() {
        // A middle click off a link: Firefox's autoscroll popup
        // (MozillaDropShadowWindowClass) shows under the pointer, as a
        // top-level window over the browser's. The first notch is the
        // popup's (Windows gives the wheel to the window under the
        // pointer, and Firefox ends autoscrolling); once it is hidden, the
        // browser's window takes the next ones.
        let ctx = windows_at(&[(0x10, 100, 100, 300, 200), (0x30, 134, 144, 32, 32)]);
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let mut wheel_to = || {
            assert!(route_input(&ctx, &mut memory, RawInput::Wheel { x: 150, y: 160, delta: -WHEEL_DELTA, horizontal: false }));
            ctx.shared.borrow_mut().gui.queue.pop_back().map(|m| m.hwnd)
        };
        assert_eq!(wheel_to(), Some(0x30));
        ctx.shared.borrow_mut().gui.windows[1].visible = false;
        assert_eq!(wheel_to(), Some(0x10));
    }

    /// The system's fonts (#493): what Windows 10 gives at 96 dpi.
    /// NONCLIENTMETRICS' caption, small caption, menu, status and message
    /// fonts and the icon title font are Segoe UI 9 (an em of 12 pixels),
    /// regular, in the ANSI and the wide structures alike;
    /// DEFAULT_GUI_FONT is still "MS Shell Dlg" 8, and a theme's system
    /// fonts are NONCLIENTMETRICS'.
    #[test]
    fn the_system_fonts_are_segoe_ui_9_and_the_gui_font_ms_shell_dlg() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let api = |memory: &mut crate::win32::nt6::testing::Sparse, dll: &str, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
        };
        let ansi = |memory: &mut crate::win32::nt6::testing::Sparse, at: u32| {
            let lf = memory.read_bytes(at, 60).unwrap();
            let face: Vec<u8> = lf[28..60].iter().copied().take_while(|&b| b != 0).collect();
            (i32::from_le_bytes(lf[0..4].try_into().unwrap()), u32::from_le_bytes(lf[16..20].try_into().unwrap()), String::from_utf8(face).unwrap())
        };
        let wide = |memory: &mut crate::win32::nt6::testing::Sparse, at: u32| {
            let lf = memory.read_bytes(at, 92).unwrap();
            let units: Vec<u16> = lf[28..92].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            (i32::from_le_bytes(lf[0..4].try_into().unwrap()), u32::from_le_bytes(lf[16..20].try_into().unwrap()), String::from_utf16(&units).unwrap())
        };
        let segoe = (-12, 400, "Segoe UI".to_string());
        // SPI_GETNONCLIENTMETRICS, NONCLIENTMETRICSA: the five LOGFONTAs.
        memory.write_bytes(0x2000, &[0xAA; 344]);
        memory.write_u32(0x2000, 340);
        assert_eq!(api(&mut memory, "USER32.dll", "SystemParametersInfoA", &[0x29, 340, 0x2000, 0]), 1);
        for at in [24, 92, 160, 220, 280] {
            assert_eq!(ansi(&mut memory, 0x2000 + at), segoe, "the LOGFONTA at {at}");
        }
        // NONCLIENTMETRICSW (with iPaddedBorderWidth, as Vista's has it),
        // as .NET's SystemFonts.MessageBoxFont asks: lfMessageFont at 408.
        memory.write_bytes(0x3000, &[0xAA; 504]);
        memory.write_u32(0x3000, 504);
        assert_eq!(api(&mut memory, "USER32.dll", "SystemParametersInfoW", &[0x29, 504, 0x3000, 0]), 1);
        for at in [24, 124, 224, 316, 408] {
            assert_eq!(wide(&mut memory, 0x3000 + at), segoe, "the LOGFONTW at {at}");
        }
        // SPI_GETICONTITLELOGFONT.
        assert_eq!(api(&mut memory, "USER32.dll", "SystemParametersInfoA", &[0x1F, 60, 0x4000, 0]), 1);
        assert_eq!(ansi(&mut memory, 0x4000), segoe);
        assert_eq!(api(&mut memory, "USER32.dll", "SystemParametersInfoW", &[0x1F, 92, 0x4100, 0]), 1);
        assert_eq!(wide(&mut memory, 0x4100), segoe);
        // GetThemeSysFont(TMT_MSGBOXFONT): the message font.
        assert_eq!(api(&mut memory, "UxTheme.dll", "GetThemeSysFont", &[0, 805, 0x4200]), 0);
        assert_eq!(wide(&mut memory, 0x4200), segoe);
        // DEFAULT_GUI_FONT: MS Shell Dlg, an em of 11 pixels (8 points).
        let font = api(&mut memory, "GDI32.dll", "GetStockObject", &[17]);
        assert_eq!(api(&mut memory, "GDI32.dll", "GetObjectA", &[font, 60, 0x5000]), 60);
        assert_eq!(ansi(&mut memory, 0x5000), (-11, 400, "MS Shell Dlg".to_string()));
    }

    /// #742: DragDetect(hwnd, pt) follows the mouse until the button is
    /// let go (FALSE), Esc is pressed (FALSE) or the pointer leaves the
    /// SM_CXDRAG x SM_CYDRAG rectangle around pt with the button held
    /// (TRUE); it takes the input meanwhile, and lets the capture go.
    #[test]
    fn drag_detect_ends_with_the_release_esc_or_a_move_out_of_the_drag_rectangle() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, visible: true, style: WS_POPUP, x: 100, y: 100, width: 300, height: 200, ..Default::default() });
        let mut memory = OnDesktop { memory: crate::win32::nt6::testing::Sparse::new(4), waits: 0 };
        let mut call = |args: &[u32], input: &[RawInput], held: u32| {
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.keys[0x01] = if held & 1 != 0 { 0x80 } else { 0 };
                shared.gui.keys[0x02] = if held & 2 != 0 { 0x80 } else { 0 };
                for event in input {
                    shared.gui.push_input(*event);
                }
            }
            let result = dispatch(&ctx, &mut memory, &ImportName::ByName("DragDetect".into()), args, 0).map(|o| o.value).unwrap();
            let left = ctx.shared.borrow_mut().gui.input.drain(..).collect::<Vec<_>>();
            (result, left)
        };
        assert_eq!(system_metric(68, 800, 600), 4, "SM_CXDRAG");
        assert_eq!(system_metric(69, 800, 600), 4, "SM_CYDRAG");
        let (move_to, up) = (|x, y| RawInput::Move { x, y }, |x, y| RawInput::Button { x, y, button: 0, down: false });
        // The button already up (its release taken elsewhere): FALSE at once.
        assert_eq!(call(&[0x10, 200, 150], &[], 0), (0, vec![]));
        // Moves inside the rectangle, then the release: FALSE.
        assert_eq!(call(&[0x10, 200, 150], &[move_to(203, 147), move_to(196, 153), up(196, 153)], 1), (0, vec![]));
        // A move out of it: TRUE; the rest of the input is the program's.
        assert_eq!(call(&[0x10, 200, 150], &[move_to(202, 150), move_to(204, 150), up(204, 150)], 1), (1, vec![up(204, 150)]));
        assert_eq!(call(&[0x10, 200, 150], &[move_to(200, 145)], 1), (1, vec![]), "up and out");
        // Esc: FALSE.
        assert_eq!(call(&[0x10, 200, 150], &[RawInput::Key { vk: 0x1B, down: true, ch: None, origin: None, given: None }, move_to(240, 150)], 1), (0, vec![move_to(240, 150)]));
        // Another button pressed: FALSE.
        assert_eq!(call(&[0x10, 200, 150], &[RawInput::Button { x: 200, y: 150, button: 1, down: true }], 1).0, 0);
        assert_eq!(ctx.shared.borrow().gui.capture, 0, "the capture let go");
        // A release already queued as a message comes first: taken, FALSE.
        ctx.shared.borrow_mut().gui.queue.push_back(GuestMessage { hwnd: 0x10, message: WM_LBUTTONUP, wparam: 0, lparam: make_long(100, 50) });
        assert_eq!(call(&[0x10, 200, 150], &[move_to(260, 150)], 1), (0, vec![move_to(260, 150)]));
        assert!(ctx.shared.borrow().gui.queue.is_empty(), "the release is never a message");
        // Queued moves (at client points), the second out of the
        // rectangle: TRUE.
        let (cx, cy) = client_screen_origin(&ctx.shared.borrow().gui, 0x10);
        ctx.shared.borrow_mut().gui.queue.push_back(GuestMessage { hwnd: 0x10, message: WM_MOUSEMOVE, wparam: 1, lparam: make_long(201 - cx, 150 - cy) });
        ctx.shared.borrow_mut().gui.queue.push_back(GuestMessage { hwnd: 0x10, message: WM_MOUSEMOVE, wparam: 1, lparam: make_long(230 - cx, 150 - cy) });
        assert_eq!(call(&[0x10, 200, 150], &[], 1).0, 1);
        assert!(ctx.shared.borrow().gui.queue.is_empty(), "both taken");
        // The right button's loop (a list view's LVN_BEGINRDRAG).
        let right_up = RawInput::Button { x: 200, y: 150, button: 1, down: false };
        ctx.shared.borrow_mut().gui.keys[0x02] = 0x80;
        ctx.shared.borrow_mut().gui.push_input(right_up);
        assert!(!drag_detect(&ctx, &mut memory, (200, 150), 1));
        ctx.shared.borrow_mut().gui.keys[0x02] = 0x80;
        ctx.shared.borrow_mut().gui.push_input(move_to(200, 160));
        assert!(drag_detect(&ctx, &mut memory, (200, 150), 1));
    }

    #[test]
    fn the_wheel_scrolls_three_lines_a_notch() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        for what in [SPI_GETWHEELSCROLLLINES, SPI_GETWHEELSCROLLCHARS] {
            memory.write_u32(0x2000, 0xAAAA).unwrap();
            let result = dispatch(&ctx, &mut memory, &ImportName::ByName("SystemParametersInfoA".into()), &[what, 0, 0x2000, 0], 0).map(|o| o.value);
            assert_eq!(result, Some(1));
            assert_eq!(memory.read_bytes(0x2000, 4), Some(3u32.to_le_bytes().to_vec()));
        }
    }

    #[test]
    fn following_a_press_ends_when_the_button_is_up() {
        // Another thread of the program took the release (it is a message
        // now): the window being dragged must not follow the pointer until
        // the next click.
        let ctx = ApiContext::default();
        let mut memory = OnDesktop { memory: crate::win32::nt6::testing::Sparse::new(4), waits: 0 };
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, visible: true, x: 100, y: 100, width: 300, height: 200, ..Default::default() });
        assert_eq!(next_raw_input_held(&ctx, &mut memory), None);
        assert_eq!(memory.waits, 0, "no wait for a release");
        // The caption dragged: a move after the release does not move it.
        ctx.shared.borrow_mut().gui.push_input(RawInput::Move { x: 400, y: 300 });
        move_size_loop(&ctx, &mut memory, 0x10, HTCAPTION, 150, 110);
        let window = ctx.shared.borrow().gui.window(0x10).map(|w| (w.x, w.y));
        assert_eq!(window, Some((100, 100)));
        // Held, the press is followed until its release.
        ctx.shared.borrow_mut().gui.keys[0x01] = 0x80;
        ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x: 400, y: 300, button: 0, down: false });
        assert!(matches!(next_raw_input_held(&ctx, &mut memory), Some(RawInput::Move { .. })));
        assert!(matches!(next_raw_input_held(&ctx, &mut memory), Some(RawInput::Button { down: false, .. })));
        assert_eq!(next_raw_input_held(&ctx, &mut memory), None, "up now");
    }

    #[test]
    fn get_key_state_answers_for_the_key_taken_not_the_keys_typed_since() {
        // Ctrl+L typed quickly (#71): Firefox peeks for a character after
        // each key, which turns all the input into messages at once; when
        // it handles the L, GetKeyState must still say Ctrl is held.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(GuestWindow { hwnd: 0x10, visible: true, ..Default::default() });
            shared.gui.focus_hwnd = 0x10;
            for (vk, down) in [(0x11, true), (0x4C, true), (0x4C, false), (0x11, false)] {
                shared.gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
            }
        }
        let state = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str| {
            dispatch(&ctx, memory, &ImportName::ByName(name.into()), &[0x11], 0).unwrap().value & 0x8000 != 0
        };
        assert_eq!(fetch_message(&ctx, &mut memory, 0, WM_CHAR, WM_CHAR, false, false), None);
        assert!(ctx.shared.borrow().gui.input.is_empty(), "all of it is messages now");
        assert!(!state(&mut memory, "GetKeyState"), "no key taken yet");
        assert!(!state(&mut memory, "GetAsyncKeyState"), "the keyboard: Ctrl is up again");
        let mut seen = Vec::new();
        while let Some(m) = fetch_message(&ctx, &mut memory, 0, WM_KEYDOWN, WM_KEYUP, true, false) {
            seen.push((m.message, m.wparam, state(&mut memory, "GetKeyState")));
        }
        assert_eq!(
            seen,
            [(WM_KEYDOWN, 0x11, true), (WM_KEYDOWN, 0x4C, true), (WM_KEYUP, 0x4C, true), (WM_KEYUP, 0x11, false)],
            "Ctrl held from its WM_KEYDOWN to its WM_KEYUP"
        );
    }

    /// A program's memory whose window procedure (at [`PROGRAM_PROC`])
    /// notes every message it is sent and answers 0.
    #[derive(Default)]
    struct Program {
        memory: Option<crate::win32::nt6::testing::Sparse>,
        sent: Vec<(u32, u32, u32, u32)>,
    }

    const PROGRAM_PROC: u32 = 0x40_9000;

    impl Program {
        fn memory(&mut self) -> &mut crate::win32::nt6::testing::Sparse {
            self.memory.get_or_insert_with(|| crate::win32::nt6::testing::Sparse::new(4))
        }
    }

    impl GuestMemory for Program {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory().read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory().write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory().write_u32(va, value)
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROGRAM_PROC);
            self.sent.push((args[0], args[1], args[2], args[3]));
            // A point is in the client area, as DefWindowProc answers for
            // a window with no frame.
            Some(if args[1] == WM_NCHITTEST { HTCLIENT as u32 } else { 0 })
        }
    }

    /// A program whose window procedure hands every message to
    /// DefWindowProc, recording each with whether the window was minimized
    /// and maximized then and, for WM_WINDOWPOSCHANGED, the SWP flags.
    struct DefProgram<'a> {
        ctx: &'a ApiContext,
        memory: crate::win32::nt6::testing::Sparse,
        sent: Vec<(u32, u32, u32, (bool, bool), u32)>,
        /// The thread calling (0: any).
        thread: u32,
    }

    impl GuestMemory for DefProgram<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROGRAM_PROC);
            assert!(self.thread == 0 || self.ctx.shared.borrow().gui.window(args[0]).is_none_or(|w| w.thread == self.thread), "{:#x} runs on its own thread", args[1]);
            let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
            let state = self.ctx.shared.borrow().gui.window(hwnd).map_or((false, false), |w| (w.minimized, w.maximized));
            let flags = if msg == WM_WINDOWPOSCHANGED {
                crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::WINDOWPOS, lparam).get32(&mut self.memory, 6)
            } else {
                0
            };
            self.sent.push((hwnd, msg, wparam, state, flags));
            let ctx = self.ctx;
            Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
        }
    }

    /// A program whose window procedure hands every message to
    /// DefWindowProc, recording WM_WINDOWPOSCHANGING's and
    /// WM_WINDOWPOSCHANGED's WINDOWPOS (x, y, cx, cy, flags) and WM_MOVE.
    struct PosProgram<'a> {
        ctx: &'a ApiContext,
        memory: crate::win32::nt6::testing::Sparse,
        seen: Vec<(u32, (i32, i32, i32, i32), u32)>,
    }

    impl GuestMemory for PosProgram<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROGRAM_PROC);
            let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
            if matches!(msg, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED) {
                let view = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::WINDOWPOS, lparam);
                let mut field = |index: usize| view.get32(&mut self.memory, index);
                let rect = (field(2) as i32, field(3) as i32, field(4) as i32, field(5) as i32);
                self.seen.push((msg, rect, field(6)));
            } else if msg == WM_MOVE {
                self.seen.push((msg, (lo(lparam), hi(lparam), 0, 0), 0));
            }
            let ctx = self.ctx;
            Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
        }
    }

    /// A parent 0x10 at 100,100 with no frame and its child 0x20 at
    /// 10,10, 80 x 24 (`visible` or hidden), and the program.
    fn pos_program(ctx: &ApiContext, visible: bool) -> PosProgram<'_> {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "MirrorMore".into(), style: WS_POPUP, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x20, class: "MirrorCtl".into(), style: WS_CHILD, parent: 0x10, wndproc: PROGRAM_PROC, visible, x: 10, y: 10, width: 80, height: 24, ..Default::default() });
        PosProgram { ctx, memory: crate::win32::nt6::testing::Sparse::new(4), seen: Vec::new() }
    }

    /// #844 (Windows Server 2022 and 2025, the MIRROR guest's run
    /// 50324295889): WM_WINDOWPOSCHANGING always comes and says what
    /// SetWindowPos was given, its x, y, size and flags as they were;
    /// WM_WINDOWPOSCHANGED comes when something changed, with the
    /// rectangle and SWP_NOSIZE or SWP_NOMOVE for what did not, and
    /// SWP_NOCLIENTSIZE (0x800) or SWP_NOCLIENTMOVE (0x1000) with them.
    #[test]
    fn set_window_pos_says_what_it_was_given_and_then_what_changed() {
        let ctx = ApiContext::default();
        let mut program = pos_program(&ctx, true);
        let placed = |program: &mut PosProgram<'_>, x: i32, y: i32, cx: i32, cy: i32, flags: u32| {
            program.seen.clear();
            set_window_pos(&ctx, program, 0x20, 0, x, y, cx, cy, flags);
            program.seen.clone()
        };
        // SWP_NOSIZE | SWP_NOZORDER to where it is: nothing changed.
        assert_eq!(placed(&mut program, 10, 10, 0, 0, 0x5), [(WM_WINDOWPOSCHANGING, (10, 10, 0, 0), 0x5)]);
        // Moved alone.
        assert_eq!(
            placed(&mut program, 12, 10, 80, 24, 0x4),
            [(WM_WINDOWPOSCHANGING, (12, 10, 80, 24), 0x4), (WM_WINDOWPOSCHANGED, (12, 10, 80, 24), 0x805), (WM_MOVE, (12, 10, 0, 0), 0)]
        );
        // Sized alone.
        let sized = placed(&mut program, 12, 10, 90, 24, 0x4);
        assert_eq!(sized[..2], [(WM_WINDOWPOSCHANGING, (12, 10, 90, 24), 0x4), (WM_WINDOWPOSCHANGED, (12, 10, 90, 24), 0x1006)]);
        // Nothing asked: WM_WINDOWPOSCHANGING alone, zeros.
        assert_eq!(placed(&mut program, 0, 0, 0, 0, 0x7), [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x7)]);
        // SWP_FRAMECHANGED with it.
        assert_eq!(placed(&mut program, 0, 0, 0, 0, 0x27), [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x27), (WM_WINDOWPOSCHANGED, (12, 10, 90, 24), 0x1827)]);
        // SWP_HIDEWINDOW: the one pair says it.
        assert_eq!(placed(&mut program, 0, 0, 0, 0, 0x97), [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x97), (WM_WINDOWPOSCHANGED, (12, 10, 90, 24), 0x1897)]);
        assert!(!ctx.shared.borrow().gui.window(0x20).unwrap().visible);
    }

    /// #844 (run 50324295889): ShowWindow of a child sends
    /// WM_WINDOWPOSCHANGING with zeros and flags 0x57, then
    /// WM_WINDOWPOSCHANGED with its rectangle and 0x1857 (hidden: 0x97
    /// and 0x1897); a top-level window shown 0x43 and 0x1847. Shown or
    /// hidden as it already is: nothing.
    #[test]
    fn show_window_sends_the_window_pos_messages() {
        let ctx = ApiContext::default();
        let mut program = pos_program(&ctx, false);
        let pos = |program: &PosProgram<'_>| program.seen.iter().filter(|m| m.0 != WM_MOVE).copied().collect::<Vec<_>>();
        show_window(&ctx, &mut program, 0x20, 5);
        assert_eq!(pos(&program), [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x57), (WM_WINDOWPOSCHANGED, (10, 10, 80, 24), 0x1857)]);
        assert_eq!(program.seen.iter().position(|m| m.0 == WM_MOVE), None, "a child's first size and move came as it was made (#860)");
        program.seen.clear();
        show_window(&ctx, &mut program, 0x20, 5);
        assert_eq!(program.seen, [], "already shown");
        show_window(&ctx, &mut program, 0x20, 0);
        assert_eq!(program.seen, [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x97), (WM_WINDOWPOSCHANGED, (10, 10, 80, 24), 0x1897)]);
        // A top-level window.
        ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().visible = false;
        program.seen.clear();
        show_window(&ctx, &mut program, 0x10, 5);
        // (#860: activated between them, it gets a second
        // WM_WINDOWPOSCHANGING, 0x0003.)
        assert_eq!(pos(&program), [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x43), (WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x3), (WM_WINDOWPOSCHANGED, (100, 100, 400, 300), 0x1847)]);
        assert_eq!((show_flags(true, true, true), show_flags(true, false, false), show_flags(false, true, true), show_flags(false, false, false)), (0x57, 0x97, 0x43, 0x97));
        assert_eq!((show_flags(false, true, false), show_flags(false, false, true), show_flags(true, true, false), show_flags(true, false, true)), (0x53, 0x83, 0x57, 0x97), "SW_SHOWNA; the active window hidden");
        assert_eq!((changed_flags(0x4, true, false), changed_flags(0x4, false, true), changed_flags(0x27, false, false)), (0x805, 0x1006, 0x1827));
    }

    /// A program whose window procedure hands every message to
    /// DefWindowProc and records the ones #860 is about: (window,
    /// message, wParam's low word or WINDOWPOS's flags).
    struct OrderProgram<'a> {
        ctx: &'a ApiContext,
        memory: crate::win32::nt6::testing::Sparse,
        seen: Vec<(u32, u32, u32)>,
    }

    impl GuestMemory for OrderProgram<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROGRAM_PROC);
            let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
            match msg {
                WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED => {
                    let view = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::WINDOWPOS, lparam);
                    let flags = view.get32(&mut self.memory, 6);
                    self.seen.push((hwnd, msg, flags));
                }
                WM_SIZE | WM_MOVE | WM_SHOWWINDOW | WM_NCACTIVATE | WM_ACTIVATE | WM_DESTROY | WM_NCDESTROY | WM_PARENTNOTIFY | WM_SETFOCUS | WM_KILLFOCUS => self.seen.push((hwnd, msg, wparam & 0xFFFF)),
                _ => {}
            }
            let ctx = self.ctx;
            Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
        }
    }

    /// A program whose window (0x20) has its own vertical scroll bar:
    /// at each WM_VSCROLL it asks GetScrollInfo and records the code,
    /// the message's position, the bar's nPos and its nTrackPos; with
    /// `follows` it then sets the bar's position to the thumb's.
    struct TrackProgram<'a> {
        ctx: &'a ApiContext,
        memory: crate::win32::nt6::testing::Sparse,
        seen: Vec<(u32, i32, i32, i32)>,
        follows: bool,
    }

    impl GuestMemory for TrackProgram<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROGRAM_PROC);
            let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
            let ctx = self.ctx;
            if msg == WM_VSCROLL {
                // SCROLLINFO: cbSize 28, fMask SIF_ALL | SIF_TRACKPOS.
                let info = 0x9000;
                self.write_u32(info, 28);
                self.write_u32(info + 4, 0x17 | 0x10);
                let got = crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &ImportName::ByName("GetScrollInfo".into()), &[hwnd, 1, info], 0).unwrap().value;
                assert_eq!(got, 1);
                let field = |program: &mut Self, at: u32| program.read_u32(info + at).unwrap() as i32;
                let (pos, track) = (field(self, 20), field(self, 24));
                self.seen.push((wparam & 0xFFFF, (wparam >> 16) as i16 as i32, pos, track));
                if self.follows && matches!(wparam & 0xFFFF, 4 | 5) {
                    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().scroll[1].2 = track;
                }
                return Some(0);
            }
            Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
        }
    }

    /// #898 (Windows Server 2022 and 2025, windows-oracle run
    /// 50468784227): while a window's scroll bar's thumb is dragged,
    /// GetScrollInfo's nTrackPos is where the thumb is — what
    /// SB_THUMBTRACK's high word says — and nPos stays what the window
    /// last set: a list view dragged from 0 hears SB_THUMBTRACK 14 with
    /// "the bar's pos 0, track pos 14", sets its position, then 27 with
    /// "pos 14, track pos 27". With the thumb let go (SB_ENDSCROLL) and
    /// at any other time nTrackPos is nPos.
    #[test]
    fn a_dragged_thumbs_place_is_get_scroll_infos_track_position() {
        const ORACLE: &str = include_str!("testdata/wrap897-windows.txt");
        for line in [
            // (#926: the press, before the pointer moves.)
            "   [the left button goes down]\n   WM_VSCROLL code 5, the message's position 0; the bar's pos 0, track pos 0; after it pos 0, track pos 0, top index 0, origin 0,0\n",
            "   [the left button goes down]\n   WM_HSCROLL code 5, the message's position 0; the bar's pos 0, track pos 0;",
            "   WM_VSCROLL code 5, the message's position 14; the bar's pos 0, track pos 14; after it pos 14, track pos 14, top index 14, origin 0,0\n",
            "   WM_VSCROLL code 5, the message's position 27; the bar's pos 14, track pos 27; after it pos 27, track pos 27, top index 27, origin 0,0\n",
            "   WM_VSCROLL code 4, the message's position 27; the bar's pos 27, track pos 27; after it pos 27, track pos 27, top index 27, origin 0,0\n",
            "   WM_VSCROLL code 8, the message's position 0; the bar's pos 27, track pos 27; after it pos 27, track pos 27, top index 27, origin 0,0\n",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        for follows in [true, false] {
            let ctx = ApiContext::default();
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.screen = (1024, 768);
                shared.gui.windows.push(GuestWindow { hwnd: 0x20, class: "Scrolled".into(), style: WS_POPUP | WS_VSCROLL, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 200, height: 200, scroll: [(0, 0, 0, 0), (0, 100, 0, 10)], ..Default::default() });
                // The left button, held on the thumb; the pointer goes
                // down twice and the button up.
                shared.gui.keys[0x01] = 0x80;
                shared.gui.input.push_back(RawInput::Move { x: 290, y: 150 });
                shared.gui.input.push_back(RawInput::Move { x: 290, y: 190 });
                shared.gui.input.push_back(RawInput::Button { x: 290, y: 190, button: 0, down: false });
            }
            assert_eq!(scroll_track_pos(&ctx, 0x20, 1), 0, "nobody drags: the position");
            let mut program = TrackProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), seen: Vec::new(), follows };
            scroll_track(&ctx, &mut program, 0x20, true, 290, 100 + SCROLL_SIZE + 3);
            let codes: Vec<u32> = program.seen.iter().map(|m| m.0).collect();
            assert_eq!(codes, [5, 5, 5, 4, 8], "follows {follows}");
            assert_eq!(program.seen.remove(0), (5, 0, 0, 0), "the press: SB_THUMBTRACK where the thumb is");
            let (first, second) = (program.seen[0].1, program.seen[1].1);
            assert!(0 < first && first < second && second <= 91, "{:?}", program.seen);
            if follows {
                // (code, the message's position, nPos, nTrackPos)
                assert_eq!(program.seen, [(5, first, 0, first), (5, second, first, second), (4, second, second, second), (8, 0, second, second)]);
            } else {
                assert_eq!(program.seen, [(5, first, 0, first), (5, second, 0, second), (4, second, 0, second), (8, 0, 0, 0)], "a window that leaves its bar alone");
            }
            assert_eq!(scroll_track_pos(&ctx, 0x20, 1), if follows { second } else { 0 });
        }
    }

    /// #897 (Windows Server 2022 and 2025, windows-oracle run
    /// 50468784227 of scripts/windows-oracle/wrap897.c): a window's menu
    /// bar wraps into the rows its width leaves it, as the window is
    /// sized: the client area starts under the last row (at 89 under
    /// three rows from 31) and is that much less high (0 in a window too
    /// low for them); WM_NCHITTEST says HTMENU over all the rows and
    /// the line under them, between the frames, and no further down
    /// than the window's bottom frame. Items appended or removed wrap
    /// the bar only at DrawMenuBar, which then tells the window
    /// (WM_WINDOWPOSCHANGED 0x0037, WM_SIZE); it tells nothing when the
    /// rows stay.
    #[test]
    fn a_windows_menu_bar_wraps_as_it_is_sized_and_at_draw_menu_bar() {
        const ORACLE: &str = include_str!("testdata/wrap897-windows.txt");
        for line in [
            "  as made: window 200 x 200, client 184 x 103 at 8,89; the bar 8 31 192 88;",
            "  WM_NCHITTEST along y = 88: 0..8=10 8..192=5 192..200=11\n",
            "  WM_NCHITTEST along y = 89: 0..8=10 8..192=1 192..200=11\n",
            "  WM_NCHITTEST along x = 180: 0..8=12 8..30=20 30..31=2 31..89=5 89..192=1 192..200=15\n",
            "   WM_WINDOWPOSCHANGED flags 0006\n   WM_SIZE 384 x 122\n  400 wide: window 400 x 200, client 384 x 122 at 8,70;",
            "  200 x 60: window 200 x 60, client 184 x 0 at 8,89; the bar 8 31 192 88;",
            "  WM_NCHITTEST along x = 20: 0..8=12 8..30=3 30..31=2 31..52=5 52..60=15\n",
            "  after AppendMenu: window 200 x 200, client 184 x 103 at 8,89;",
            "  (DrawMenuBar)\n   WM_NCCALCSIZE 1\n   WM_NCPAINT\n   WM_WINDOWPOSCHANGED flags 0037\n   WM_SIZE 184 x 84\n  after DrawMenuBar: window 200 x 200, client 184 x 84 at 8,108; the bar 8 31 192 107;",
        ] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, FRAME_WINDOW);
        let item = |label: &str| crate::win32::MenuItem { id: 1, text: label.encode_utf16().collect(), ..Default::default() };
        {
            let mut shared = ctx.shared.borrow_mut();
            let items = ["&File", "&Edit", "&View", "&Window", "&Help", "&Tools", "&Options", "&Language", "&Settings"].map(item).to_vec();
            shared.gui.menus.insert(0x500, crate::win32::GuestMenu { items, popup: false });
            let w = shared.gui.window_mut(0x20).unwrap();
            (w.menu, w.visible, w.x, w.y) = (0x500, true, 300, 200);
            w.style |= WS_VISIBLE;
        }
        let sized = |program: &mut OrderProgram, width: i32, height: i32| {
            program.seen.clear();
            // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
            assert!(set_window_pos(&ctx, program, 0x20, 0, 0, 0, width, height, 0x2 | 0x4 | 0x10));
        };
        // (Rows, where the client area starts down, its size.)
        let state = || {
            let shared = ctx.shared.borrow();
            let w = shared.gui.window(0x20).unwrap();
            (w.menu_rows + 1, nc_insets(w).1, client_size(w))
        };
        let rects = || crate::win32::menu::bar_rects(&ctx.shared.borrow(), 0x20);
        let (frame, top) = (8, 8 + CAPTION_HEIGHT);
        sized(&mut program, 1000, 200);
        assert_eq!(state(), (1, top + MENU_HEIGHT, (984, 200 - 16 - CAPTION_HEIGHT - MENU_HEIGHT)));
        let widths: Vec<(i32, u32)> = rects().iter().map(|r| (r.width(), 0)).collect();
        let mut most = 1;
        for width in [400, 250, 200, 172, 150, 136] {
            let before = state().0;
            sized(&mut program, width, 200);
            let (laid, rows) = crate::win32::menu::bar_layout(&widths, width - 2 * frame);
            assert_eq!(state(), (rows, top + rows * 19 + 1, (width - 16, 200 - 16 - CAPTION_HEIGHT - rows * 19 - 1)), "{width} wide");
            let on_screen: Vec<Rect> = laid.iter().map(|r| r.offset(300 + frame, 200 + top)).collect();
            assert_eq!(rects(), on_screen, "{width} wide");
            // The window is told its client area's new size, and that
            // it moved when the rows changed.
            let told = program.seen.iter().find(|m| m.1 == WM_WINDOWPOSCHANGED).map(|m| m.2);
            assert_eq!(told, Some(if rows == before { 0x1016 } else { 0x0016 }), "{width} wide: {rows} rows from {before}");
            assert!(program.seen.contains(&(0x20, WM_SIZE, 0)), "{width} wide");
            most = most.max(rows);
        }
        assert!(most >= 4, "{most} rows in the narrowest");
        // (#925: no narrower. Asked to be 100 or 60 wide, the window is
        // 136, its client area 120 wide, as on Windows.)
        for line in ["  100 wide: window 136 x 200, client 120 x 65 at 8,127;", "  60 wide: window 136 x 200, client 120 x 65 at 8,127;"] {
            assert!(ORACLE.contains(line), "{line}");
        }
        let narrowest = state();
        for width in [100, 60] {
            sized(&mut program, width, 200);
            assert_eq!(ctx.shared.borrow().gui.window(0x20).unwrap().width, 136);
            assert_eq!((state(), state().2 .0), (narrowest, 120), "asked to be {width} wide");
        }
        // WM_NCHITTEST: the rows and the line under them are the menu
        // bar, between the frames; the client area is under them.
        let rows = state().0;
        let hit = |x: i32, y: i32| nc_hit_test(ctx.shared.borrow().gui.window(0x20).unwrap(), x, y);
        let bottom = top + rows * 19 + 1;
        for y in [top, top + 19, bottom - 2, bottom - 1] {
            assert!((frame..136 - frame).all(|x| hit(x, y) == HTMENU), "y {y}");
        }
        assert!((frame..136 - frame).all(|x| hit(x, bottom) == HTCLIENT));
        assert_eq!(hit(50, top - 1), HTCAPTION);
        // The bar is drawn in its rows: the last row's label, and the
        // line under it.
        {
            let last = rects().last().unwrap().offset(-300, -200);
            let mut shared = ctx.shared.borrow_mut();
            paint_nc(&mut shared, 0x20);
            let surface = shared.gdi.surfaces.get(&0x20).unwrap();
            assert_eq!(last.bottom, bottom - 1);
            let ground = surface.get(last.left + 1, last.top + 1);
            assert!((last.left..last.right).any(|x| (last.top..last.bottom).any(|y| surface.get(x, y) != ground)), "the label");
            let line = surface.get(frame, bottom - 1);
            assert_ne!(line, ground);
            assert!((frame..136 - frame).all(|x| surface.get(x, bottom - 1) == line), "the line under the rows");
        }
        // A window too low for its rows: no client area, and the bar as
        // far as its bottom frame.
        sized(&mut program, 136, 60);
        assert_eq!(state(), (rows, bottom, (120, 0)));
        assert_eq!((hit(20, top), hit(20, 60 - frame - 1), hit(20, 60 - 1)), (HTMENU, HTMENU, HTBOTTOM));
        // Items appended: the bar's rows stay until DrawMenuBar.
        let api = |program: &mut OrderProgram, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, program, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value;
        sized(&mut program, 200, 200);
        let rows = state().0;
        program.seen.clear();
        assert_eq!(api(&mut program, "DrawMenuBar", &[0x20]), 1);
        assert_eq!(program.seen, [], "the rows stay: nothing told");
        ctx.shared.borrow_mut().gui.menus.get_mut(&0x500).unwrap().items.push(item("&Wide tenth item, wider than the window"));
        assert_eq!(state().0, rows, "not yet");
        assert_eq!(rects()[9].top, 200 + top + rows * 19, "though GetMenuItemRect says its row");
        assert_eq!(api(&mut program, "DrawMenuBar", &[0x20]), 1);
        assert_eq!(state(), (rows + 1, top + (rows + 1) * 19 + 1, (184, 200 - 16 - CAPTION_HEIGHT - (rows + 1) * 19 - 1)));
        assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x37), (0x20, WM_SIZE, 0)]);
        // Items removed: one row again, at DrawMenuBar.
        ctx.shared.borrow_mut().gui.menus.get_mut(&0x500).unwrap().items.truncate(3);
        assert_eq!(state().0, rows + 1);
        api(&mut program, "DrawMenuBar", &[0x20]);
        assert_eq!(state(), (1, top + MENU_HEIGHT, (184, 200 - 16 - CAPTION_HEIGHT - MENU_HEIGHT)));
        // No menu: no rows. The bar of ten again: its rows (SetMenu).
        let items = ctx.shared.borrow().gui.menus[&0x500].items.clone();
        ctx.shared.borrow_mut().gui.menus.insert(0x501, crate::win32::GuestMenu { items: [items.clone(), items.clone(), items].concat(), popup: false });
        // (#924: the client area moved and changed size, which
        // WM_WINDOWPOSCHANGED says: 0x0037, neither SWP_NOCLIENTSIZE nor
        // SWP_NOCLIENTMOVE; the menu the window has set again: 0x1837,
        // as for any SWP_FRAMECHANGED that changes nothing.)
        for line in ["  (SetMenu(0))\n   WM_NCCALCSIZE 1\n   WM_NCPAINT\n   WM_WINDOWPOSCHANGED flags 0037\n   WM_SIZE 184 x 161\n", "  (SetMenu of a bar of 9 again)\n   WM_NCCALCSIZE 1\n   WM_NCPAINT\n   WM_WINDOWPOSCHANGED flags 0037\n   WM_SIZE 184 x 103\n"] {
            assert!(ORACLE.contains(line), "{line}");
        }
        assert!(include_str!("testdata/track925-windows.txt").contains("    WM_WINDOWPOSCHANGING given 0 x 0 flags 0037\n    WM_WINDOWPOSCHANGING after DefWindowProc 0 x 0 flags 0037\n    WM_NCCALCSIZE 1\n    WM_WINDOWPOSCHANGED 10 x 10 flags 1837\n"));
        program.seen.clear();
        assert_eq!(api(&mut program, "SetMenu", &[0x20, 0]), 1);
        assert_eq!(state(), (1, top, (184, 200 - 16 - CAPTION_HEIGHT)));
        assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x37), (0x20, WM_SIZE, 0)]);
        program.seen.clear();
        assert_eq!(api(&mut program, "SetMenu", &[0x20, 0x501]), 1);
        let rows = state().0;
        assert!(rows > 1);
        assert_eq!(state(), (rows, top + rows * 19 + 1, (184, 200 - 16 - CAPTION_HEIGHT - rows * 19 - 1)));
        assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x37), (0x20, WM_SIZE, 0)]);
        program.seen.clear();
        assert_eq!(api(&mut program, "SetMenu", &[0x20, 0x501]), 1);
        assert_eq!(program.seen[..2], [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x1837)]);
    }

    /// #925: a program whose windows' procedure is the one of
    /// scripts/windows-oracle/track925.c, saying what it is told in that
    /// program's words. `mode`: 0 DefWindowProc's answers; 1, 2 and 7 it
    /// answers WM_GETMINMAXINFO with a ptMinTrackSize of 20 x 20, 300 x
    /// 250 and 5 x 5; 3 it answers WM_WINDOWPOSCHANGING itself; 4 a
    /// ptMaxTrackSize of 150 x 120; 5 it answers WM_GETMINMAXINFO itself,
    /// leaving what it was given; 6 at least 500 x 400 and at most 150 x
    /// 120.
    struct HeldProgram<'a> {
        ctx: &'a ApiContext,
        memory: crate::win32::nt6::testing::Sparse,
        said: Vec<String>,
        mode: u32,
    }

    impl HeldProgram<'_> {
        fn min_max(&mut self, at: u32) -> Vec<i32> {
            self.memory.read_bytes(at, 40).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
        }
    }

    impl GuestMemory for HeldProgram<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROGRAM_PROC);
            let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
            let ctx = self.ctx;
            let track = |m: &[i32]| format!("max size {} x {} at {},{}; track {} x {} to {} x {}", m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9]);
            match msg {
                WM_GETMINMAXINFO => {
                    let given = self.min_max(lparam);
                    self.said.push(format!("WM_GETMINMAXINFO given: {}", track(&given)));
                    if self.mode == 5 {
                        return Some(0);
                    }
                    let result = def_window_proc(ctx, self, hwnd, msg, wparam, lparam);
                    let after = self.min_max(lparam);
                    self.said.push(format!("WM_GETMINMAXINFO after DefWindowProc: {}", track(&after)));
                    let (min, max): (Option<(i32, i32)>, Option<(i32, i32)>) = match self.mode {
                        1 => (Some((20, 20)), None),
                        2 => (Some((300, 250)), None),
                        4 => (None, Some((150, 120))),
                        6 => (Some((500, 400)), Some((150, 120))),
                        7 => (Some((5, 5)), None),
                        _ => (None, None),
                    };
                    for (at, point) in [(24, min), (32, max)] {
                        if let Some((x, y)) = point {
                            self.write_u32(lparam + at, x as u32);
                            self.write_u32(lparam + at + 4, y as u32);
                        }
                    }
                    return Some(result);
                }
                WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED => {
                    let view = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::WINDOWPOS, lparam);
                    let read = |memory: &mut crate::win32::nt6::testing::Sparse| (view.get32(memory, 4) as i32, view.get32(memory, 5) as i32, view.get32(memory, 6));
                    let (cx, cy, flags) = read(&mut self.memory);
                    if msg == WM_WINDOWPOSCHANGED {
                        self.said.push(format!("WM_WINDOWPOSCHANGED {cx} x {cy} flags {flags:04x}"));
                    } else {
                        self.said.push(format!("WM_WINDOWPOSCHANGING given {cx} x {cy} flags {flags:04x}"));
                        if self.mode == 3 {
                            return Some(0);
                        }
                        let result = def_window_proc(ctx, self, hwnd, msg, wparam, lparam);
                        let (cx, cy, flags) = read(&mut self.memory);
                        self.said.push(format!("WM_WINDOWPOSCHANGING after DefWindowProc {cx} x {cy} flags {flags:04x}"));
                        return Some(result);
                    }
                }
                WM_NCCREATE | WM_CREATE => {
                    let view = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::CREATESTRUCT, lparam);
                    let (cy, cx) = (view.get32(&mut self.memory, 4) as i32, view.get32(&mut self.memory, 5) as i32);
                    self.said.push(format!("{} {cx} x {cy}", if msg == WM_CREATE { "WM_CREATE" } else { "WM_NCCREATE" }));
                }
                WM_SIZE => self.said.push(format!("WM_SIZE {wparam}: {} x {}", lparam & 0xFFFF, lparam >> 16)),
                _ => {}
            }
            Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
        }
    }

    const TRACK_ORACLE: &str = include_str!("testdata/track925-windows.txt");

    /// What Windows' window of `style` (the measurement's name for it)
    /// said in `mode` at `step`, a line like "(MoveWindow 60,60 10 x
    /// 10)": the messages, without the two this program is not told
    /// (WM_NCCALCSIZE, which OTW sends 64-bit programs only, and the
    /// hook's HCBT_CREATEWND), and with Windows' numbers changed to
    /// OTW's (`ours`: its frames are 4 wide, Windows' 8, or 7 without a
    /// caption).
    fn windows_said(mode: u32, style: &str, step: &str, ours: &[(&str, &str)]) -> Vec<String> {
        let lines = TRACK_ORACLE.lines().skip_while(|line| !line.starts_with(&format!(" mode {mode} (")));
        let mut lines = lines.skip_while(|line| !line.starts_with(&format!("  {style} (style "))).skip_while(|line| line.trim() != step).skip(1);
        let said: Vec<String> = lines
            .by_ref()
            .take_while(|line| line.starts_with("    "))
            .filter(|line| !line.contains("WM_NCCALCSIZE") && !line.contains("HCBT_CREATEWND"))
            .map(|line| ours.iter().fold(line.trim().to_string(), |line, (windows, otw)| line.replace(windows, otw)))
            .collect();
        assert!(!said.is_empty() || style.ends_with("WS_POPUP"), "{mode} {style} {step}");
        said
    }

    /// Windows' numbers in OTW's frames, which are Windows' since #896:
    /// nothing to change.
    const CAPTIONED: &[(&str, &str)] = &[];
    const POPUP_CAPTION: &[(&str, &str)] = &[];
    const UNCAPTIONED: &[(&str, &str)] = &[];

    /// #925 (Windows Server 2022 and 2025, run 50481905052, kept as
    /// testdata/track925-windows.txt): the rule itself, over every
    /// window the measurement made (44 styles with DefWindowProc's
    /// answers, 7 under each of 8 procedures, and windows made 30000 x
    /// 30000), with Windows' frames put in: which windows are held, the
    /// ptMinTrackSize and ptMaxTrackSize WM_GETMINMAXINFO is given, and
    /// the size after CreateWindowEx, SetWindowPos, MoveWindow,
    /// DeferWindowPos and SetWindowPlacement (held), and after
    /// SWP_NOSENDCHANGING and a placement with SWP_NOSIZE (not held).
    #[test]
    fn a_windows_size_is_held_where_windows_holds_it() {
        let numbers = |text: &str| text.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|word| word.parse::<i32>().ok()).collect::<Vec<i32>>();
        let hex = |text: &str| u32::from_str_radix(text.split(|c: char| !c.is_ascii_hexdigit()).next().unwrap(), 16).unwrap();
        let section = TRACK_ORACLE.lines().take_while(|line| !line.starts_with("MenuItemFromPoint"));
        // (style, ex style, mode) of the window the lines are about.
        let mut window = None;
        let (mut sizes, mut asked) = (0, 0);
        for line in section {
            if line.starts_with("  ") && !line.starts_with("   ") && line.ends_with(':') {
                window = if let Some((_, rest)) = line.split_once("(style ") {
                    let (style, rest) = rest.split_once(" ex ").unwrap();
                    Some((hex(style), hex(rest), numbers(rest.rsplit_once("mode ").unwrap().1)[0]))
                } else {
                    let (style, mode) = line.trim().strip_prefix("style ").unwrap().split_once(", mode ").unwrap();
                    Some((hex(style), 0, numbers(mode)[0]))
                };
                continue;
            }
            let Some((style, ex_style, mode)) = window else { continue };
            // Windows' frames: 8 under a caption, 7 without.
            let frame = if track_captioned(style) { 8 } else { 7 };
            let given = given_min_track(style, ex_style, 8, frame);
            let limit = max_track_metric((1024, 768), 8);
            if let Some(told) = line.trim().strip_prefix("WM_GETMINMAXINFO given: ") {
                // (A child's: its parent's client area, 584 x 461 there.)
                let area = if style & WS_CHILD != 0 { (584, 461) } else { (1024, 768) };
                assert!(tracks_size(style), "{line}");
                assert_eq!(numbers(told), [area.0 + 2 * frame, area.1 + 2 * frame, -frame, -frame, given.0, given.1, limit.0, limit.1], "{style:#x} {ex_style:#x}: {line}");
                asked += 1;
                continue;
            }
            // "   step: 136 x 39" or "   step: window 136 x 39, client …".
            if !line.starts_with("   ") || line.starts_with("    ") || line.starts_with("   (") {
                continue;
            }
            let Some((step, rest)) = line.trim().split_once(": ") else { continue };
            let got = numbers(rest);
            let (min, max) = match mode {
                1 => ((20, 20), limit),
                2 => ((300, 250), limit),
                4 => (given, (150, 120)),
                6 => ((500, 400), (150, 120)),
                7 => ((5, 5), limit),
                _ => (given, limit),
            };
            let placed = |size: (i32, i32)| if tracks_size(style) && mode != 3 { held_size(size, min, max, least_size(style, ex_style, 8, frame)) } else { size };
            let expected = if step.starts_with("made") {
                let size = if step.contains("30000") { (30000, 30000) } else { (10, 10) };
                if tracks_size(style) { held_size(size, min, max, (2 * frame, 2 * frame)) } else { size }
            } else if step.contains("SWP_NOSENDCHANGING") || step == "SWP_FRAMECHANGED alone" || step == "moved alone" {
                (10, 10)
            } else if step.contains("200 x 150") {
                placed((200, 150))
            } else if step.contains("100 x 20") {
                placed((100, 20))
            } else if step.contains("30000") {
                placed((30000, 30000))
            } else {
                placed((10, 10))
            };
            assert_eq!((got[0], got[1]), expected, "{style:#x} {ex_style:#x} mode {mode}: {line}");
            sizes += 1;
        }
        assert!(sizes >= 1300 && asked >= 90, "{sizes} sizes, {asked} WM_GETMINMAXINFO");
        // A captioned window is at least 136 x 39, its client area 120
        // wide; the metrics say the same, as on Windows (#896).
        assert_eq!((min_track_metric(8), max_track_metric((1024, 768), 8)), ((136, 39), (1044, 788)), "Windows' SM_CXMINTRACK and SM_CXMAXTRACK");
        assert_eq!([28, 29, 34, 35, 59, 60].map(|index| system_metric(index, 1024, 768)), [136, 39, 136, 39, 1044, 788]);
        let window = GuestWindow { style: FRAME_WINDOW, ..Default::default() };
        assert_eq!(least_size_of(&window), (136, 39));
        assert_eq!(client_size(&GuestWindow { width: 136, height: 39, ..window }), (120, 0));
    }

    /// #925: the messages. A window of each kind, hidden, 200 x 150 (or
    /// what Windows' was by then), is moved and sized to 10 x 10 or 30000
    /// x 30000 and says what Windows' window said, in OTW's numbers:
    /// DefWindowProc's WM_WINDOWPOSCHANGING asks WM_GETMINMAXINFO and
    /// leaves the held size in the WINDOWPOS, which is what happens; a
    /// WS_POPUP window is asked nothing; a window that answers
    /// WM_WINDOWPOSCHANGING itself is 10 x 10.
    #[test]
    fn def_window_proc_holds_the_size_at_wm_windowposchanging() {
        const THICK_POPUP: u32 = WS_POPUP | WS_THICKFRAME;
        const MOVE: &str = "(MoveWindow 60,60 10 x 10)";
        const HUGE: &str = "(SetWindowPos 30000 x 30000)";
        for (mode, name, style, from, step, ours, becomes) in [
            (0, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (200, 150), MOVE, CAPTIONED, (136, 39)),
            (0, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (200, 150), HUGE, CAPTIONED, (1044, 788)),
            (0, "WS_POPUP", WS_POPUP, (200, 150), MOVE, CAPTIONED, (10, 10)),
            (0, "WS_POPUP | WS_THICKFRAME", THICK_POPUP, (200, 150), MOVE, UNCAPTIONED, (14, 14)),
            (0, "WS_POPUP | WS_CAPTION", WS_POPUP | WS_CAPTION, (200, 150), MOVE, POPUP_CAPTION, (10, 10)),
            (1, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (200, 150), MOVE, CAPTIONED, (136, 39)),
            (1, "WS_POPUP | WS_THICKFRAME", THICK_POPUP, (200, 150), MOVE, UNCAPTIONED, (20, 20)),
            (2, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (300, 250), MOVE, CAPTIONED, (300, 250)),
            // (10 x 10: no client area inside the frames.)
            (3, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (200, 150), MOVE, CAPTIONED, (10, 10)),
            (4, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (150, 120), HUGE, CAPTIONED, (150, 120)),
            (5, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (200, 150), MOVE, CAPTIONED, (136, 39)),
            (6, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (500, 400), MOVE, CAPTIONED, (500, 400)),
            (7, "WS_POPUP | WS_THICKFRAME", THICK_POPUP, (200, 150), MOVE, UNCAPTIONED, (14, 14)),
        ] {
            let ctx = ApiContext::default();
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.screen = (1024, 768);
                shared.gui.windows.push(GuestWindow { hwnd: 0x20, class: "Track".into(), style, wndproc: PROGRAM_PROC, x: 50, y: 50, width: from.0, height: from.1, ..Default::default() });
            }
            let mut program = HeldProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), said: Vec::new(), mode };
            if step == MOVE {
                // MoveWindow: SWP_NOZORDER | SWP_NOACTIVATE.
                set_window_pos(&ctx, &mut program, 0x20, 0, 60, 60, 10, 10, 0x14);
            } else {
                set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 30000, 30000, 0x16);
            }
            assert_eq!(program.said, windows_said(mode, name, step, ours), "mode {mode}, {name}, {step}");
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(0x20).unwrap();
            assert_eq!((window.width, window.height), becomes, "mode {mode}, {name}, {step}");
        }
        // A placement without a size asks nothing and holds nothing: a
        // window 10 x 10 (by SWP_NOSENDCHANGING there) stays so when it
        // is moved or its frame changes, and is held when it is given
        // the size it has.
        for line in ["   SWP_FRAMECHANGED alone: 10 x 10\n   moved alone: 10 x 10\n   SetWindowPos 10 x 10 again: 136 x 39\n", "    WM_WINDOWPOSCHANGING given 0 x 0 flags 0037\n    WM_WINDOWPOSCHANGING after DefWindowProc 0 x 0 flags 0037\n"] {
            assert!(TRACK_ORACLE.contains(line), "{line}");
        }
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x20, class: "Track".into(), style: FRAME_WINDOW, wndproc: PROGRAM_PROC, x: 50, y: 50, width: 10, height: 10, ..Default::default() });
        let mut program = HeldProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), said: Vec::new(), mode: 0 };
        let size = || ctx.shared.borrow().gui.window(0x20).map(|w| (w.width, w.height)).unwrap();
        set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 0, 0, 0x37);
        set_window_pos(&ctx, &mut program, 0x20, 0, 70, 70, 0, 0, 0x15);
        assert_eq!(size(), (10, 10));
        assert!(!program.said.iter().any(|line| line.contains("WM_GETMINMAXINFO")), "{:?}", program.said);
        set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 10, 10, 0x16);
        assert_eq!(size(), (136, 39));
        // A sizing frame without a caption: no smaller than its two
        // frames (14 x 14, as on Windows).
        ctx.shared.borrow_mut().gui.window_mut(0x20).unwrap().style = WS_POPUP | WS_THICKFRAME;
        set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 5, 5, 0x16);
        assert_eq!(size(), (14, 14));
    }

    /// #925: CreateWindowEx. A window with a sizing frame, or neither
    /// WS_POPUP nor WS_CHILD, is sent WM_GETMINMAXINFO before
    /// WM_NCCREATE and made no smaller than the ptMinTrackSize it left
    /// there (20 x 20 if it says so: the least DefWindowProc leaves
    /// later does not count here, only its two frames, 16 x 16 on
    /// Windows) and no larger than the ptMaxTrackSize; WM_NCCREATE and
    /// WM_CREATE still say 10 x 10. A WS_POPUP window is made as asked.
    #[test]
    fn create_window_holds_the_size_between_the_windows_track_sizes() {
        for (mode, name, style, asked, ours, made) in [
            (0, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (136, 39)),
            (0, "WS_POPUP", WS_POPUP, 10, CAPTIONED, (10, 10)),
            (0, "WS_POPUP | WS_THICKFRAME", WS_POPUP | WS_THICKFRAME, 10, UNCAPTIONED, (14, 14)),
            (0, "WS_POPUP | WS_CAPTION", WS_POPUP | WS_CAPTION, 10, POPUP_CAPTION, (10, 10)),
            (1, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (20, 20)),
            (2, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (300, 250)),
            (3, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (136, 39)),
            (6, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (500, 400)),
            // (Its two frames are 16, more than was asked.)
            (7, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (16, 16)),
            (0, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 30000, CAPTIONED, (1044, 788)),
            (4, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 30000, CAPTIONED, (150, 120)),
        ] {
            let ctx = ApiContext::default();
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.screen = (1024, 768);
                shared.gui.classes.push(crate::win32::GuestClass { name: "Track".into(), wndproc: PROGRAM_PROC, atom: 0xC925, ..Default::default() });
            }
            let mut program = HeldProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), said: Vec::new(), mode };
            let hwnd = create_window(&ctx, &mut program, CreateParams { class: "Track".into(), style, x: 50, y: 50, width: asked, height: asked, ..CreateParams::default() });
            assert_ne!(hwnd, 0);
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(hwnd).unwrap();
            assert_eq!((window.width, window.height), made, "mode {mode}, {name}, {asked}");
            if asked == 10 {
                // (The two frames, 16 x 16, where the window said 5 x 5.)
                let said = windows_said(mode, name, "(CreateWindowEx 10 x 10)", ours);
                assert_eq!(program.said, said, "mode {mode}, {name}");
            } else {
                let line = format!("  style {style:08x}, mode {mode}:\n   made 30000 x 30000: {} x {}\n", made.0, made.1);
                assert!(TRACK_ORACLE.contains(&line), "{line}");
            }
        }
        for line in ["  style 80000000, mode 0:\n   made 30000 x 30000: 30000 x 30000\n", "   made 10 x 10: window 16 x 16, client 0 x 0, style 04cf0000 ex 00000100\n", "    HCBT_CREATEWND 10 x 10\n    WM_GETMINMAXINFO given: max size 1040 x 784 at -8,-8; track 136 x 39 to 1044 x 788\n"] {
            assert!(TRACK_ORACLE.contains(line), "{line}");
        }
    }

    /// A program of an owner "A" (0x10), a popup "P" (0x20) and P's
    /// child (0x30), their procedure DefWindowProc: what #895's
    /// measurement printed of each message, in its words. P answers
    /// WM_MOUSEACTIVATE with `answer` when it has one.
    struct ClickProgram<'a> {
        ctx: &'a ApiContext,
        memory: crate::win32::nt6::testing::Sparse,
        said: Vec<String>,
        answer: Option<u32>,
    }

    fn click_name(hwnd: u32) -> &'static str {
        match hwnd {
            0x10 => "A",
            0x20 => "P",
            0x30 => "P's child",
            _ => "another",
        }
    }

    impl GuestMemory for ClickProgram<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROGRAM_PROC);
            let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
            let (ctx, name) = (self.ctx, click_name(hwnd));
            match msg {
                WM_MOUSEACTIVATE => {
                    let (result, how) = match self.answer.filter(|_| hwnd == 0x20) {
                        Some(answer) => (answer, "answered"),
                        None => (def_window_proc(ctx, self, hwnd, msg, wparam, lparam), "DefWindowProc answers"),
                    };
                    self.said.push(format!("{name}: WM_MOUSEACTIVATE hit {} message {:04x}, {how} {result}", lo(lparam), hi(lparam)));
                    return Some(result);
                }
                WM_NCACTIVATE => self.said.push(format!("{name}: WM_NCACTIVATE {wparam}")),
                WM_ACTIVATE => self.said.push(format!("{name}: WM_ACTIVATE {} (minimized {}) other \"{}\"", wparam & 0xFFFF, wparam >> 16, click_name(lparam))),
                WM_KILLFOCUS => self.said.push(format!("{name}: WM_KILLFOCUS")),
                WM_SETFOCUS => self.said.push(format!("{name}: WM_SETFOCUS")),
                WM_PARENTNOTIFY => self.said.push(format!("{name}: WM_PARENTNOTIFY {:04x}", wparam & 0xFFFF)),
                _ => {}
            }
            Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
        }
    }

    impl ClickProgram<'_> {
        /// The messages waiting, from `min` to `max`, taken.
        fn take(&mut self, min: u32, max: u32) {
            let ctx = self.ctx;
            for _ in 0..8 {
                let Some(m) = fetch_message(ctx, self, 0, min, max, true, false) else { break };
                let name = click_name(m.hwnd);
                match m.message {
                    WM_LBUTTONDOWN => self.said.push(format!("{name}: WM_LBUTTONDOWN")),
                    WM_LBUTTONUP => self.said.push(format!("{name}: WM_LBUTTONUP")),
                    WM_RBUTTONDOWN => self.said.push(format!("{name}: WM_RBUTTONDOWN")),
                    WM_RBUTTONUP => self.said.push(format!("{name}: WM_RBUTTONUP")),
                    WM_KEYDOWN => self.said.push(format!("{name}: WM_KEYDOWN {:02X}", m.wparam)),
                    WM_KEYUP => self.said.push(format!("{name}: WM_KEYUP {:02X}", m.wparam)),
                    _ => {}
                }
            }
        }

        /// A click of `button` at (x, y) on the screen.
        fn click(&mut self, x: i32, y: i32, button: u8) {
            let ctx = self.ctx;
            for down in [true, false] {
                route_input(ctx, self, RawInput::Button { x, y, button, down });
                self.take(WM_LBUTTONDOWN, WM_RBUTTONUP);
            }
        }

        /// The key X, pressed and let go.
        fn key(&mut self) {
            let ctx = self.ctx;
            for down in [true, false] {
                route_input(ctx, self, RawInput::Key { vk: 0x58, down, ch: down.then_some(0x78), origin: None, given: None });
                self.take(WM_KEYDOWN, WM_KEYUP);
            }
        }

        /// The active window, the one with the focus and the foreground
        /// one (the active one: there is one desktop).
        fn active(&mut self) {
            let (active, focus) = {
                let shared = self.ctx.shared.borrow();
                (shared.gui.active_hwnd, shared.gui.focus_hwnd)
            };
            self.said.push(format!("(active \"{0}\", focus \"{1}\", foreground \"{0}\")", click_name(active), click_name(focus)));
        }
    }

    /// The owner A (WS_OVERLAPPEDWINDOW, 250 x 150 at 100,100, active,
    /// with the focus) and a hidden P of `style` and `ex_style`, 120 x 80
    /// at 400,120, `owned` by A or by nobody, with a child with `child`.
    fn click_program(ctx: &ApiContext, style: u32, ex_style: u32, owned: bool, child: bool) -> ClickProgram<'_> {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        let window = |hwnd: u32, style: u32, x: i32, y: i32, width: i32, height: i32| GuestWindow { hwnd, class: "Wrap897".into(), style, wndproc: PROGRAM_PROC, x, y, width, height, ..Default::default() };
        shared.gui.windows.push(GuestWindow { visible: true, ..window(0x10, FRAME_WINDOW | WS_VISIBLE, 100, 100, 250, 150) });
        shared.gui.windows.push(GuestWindow { ex_style, owner: if owned { 0x10 } else { 0 }, ..window(0x20, style, 400, 120, 120, 80) });
        if child {
            shared.gui.windows.push(GuestWindow { parent: 0x20, visible: true, ..window(0x30, WS_CHILD | WS_VISIBLE, 10, 10, 50, 30) });
        }
        shared.gui.active_hwnd = 0x10;
        shared.gui.focus_hwnd = 0x10;
        ClickProgram { ctx, memory: crate::win32::nt6::testing::Sparse::new(4), said: Vec::new(), answer: None }
    }

    /// The lines of #895's measurement under `title`, without the
    /// window positions (the owner's follow its popup's here as they
    /// do not on Windows) and WM_CHAR (TranslateMessage's).
    fn oracle_895(title: &str) -> Vec<&'static str> {
        const ORACLE: &str = include_str!("testdata/wrap897-windows.txt");
        let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with(title));
        assert!(lines.next().is_some(), "no section {title:?}");
        lines.take_while(|l| l.starts_with("  ")).map(|l| l.trim()).filter(|l| !l.contains("WM_WINDOWPOS") && !l.contains("WM_CHAR")).collect()
    }

    /// #895 (Windows Server 2022 and 2025, windows-oracle run
    /// 50468784227 of scripts/windows-oracle/wrap897.c): a click into a
    /// window with WS_EX_NOACTIVATE whose procedure is DefWindowProc
    /// activates it, as it does one without the style. DefWindowProc
    /// answers WM_MOUSEACTIVATE with MA_ACTIVATE; the active window gets
    /// WM_NCACTIVATE 0 and WM_ACTIVATE 0, the popup WM_NCACTIVATE 1 and
    /// WM_ACTIVATE 2, the focus goes over, the popup gets the button,
    /// and the keys after that. So for a popup owned or not, a tool
    /// window or not, topmost, one with a caption, and for a click on
    /// its child (the child is asked, its parent told first and asked
    /// by DefWindowProc). A press on the active window itself asks
    /// nothing (the right click that follows); the next click into the
    /// owner activates that. Shown with SW_SHOWNA the popup is not
    /// active; SW_SHOW activates it, WS_EX_NOACTIVATE or not.
    #[test]
    fn a_click_into_a_window_that_does_not_activate_activates_it() {
        const NOACTIVATE: u32 = 0x0800_0000;
        const TOOL: u32 = 0x80;
        const BORDER: u32 = 0x0080_0000;
        for (title, style, ex_style, owned, child, show) in [
            (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, owned by A (style", WS_POPUP | BORDER, NOACTIVATE | TOOL, true, false, 8),
            (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE, owned by A (style", WS_POPUP | BORDER, NOACTIVATE, true, false, 8),
            (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, not owned (style", WS_POPUP | BORDER, NOACTIVATE | TOOL, false, false, 8),
            (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, not owned (style", WS_POPUP | BORDER, NOACTIVATE | TOOL | WS_EX_TOPMOST, false, false, 8),
            (" WS_POPUP | WS_BORDER, WS_EX_TOOLWINDOW (no WS_EX_NOACTIVATE), owned by A (style", WS_POPUP | BORDER, TOOL, true, false, 8),
            (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, owned by A, the click on a child of it (style", WS_POPUP | BORDER, NOACTIVATE | TOOL, true, true, 8),
            (" WS_OVERLAPPEDWINDOW, WS_EX_NOACTIVATE, not owned (style", FRAME_WINDOW, NOACTIVATE, false, false, 8),
            (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, owned by A, shown with SW_SHOW (style", WS_POPUP | BORDER, NOACTIVATE | TOOL, true, false, 5),
        ] {
            let windows = oracle_895(title);
            let end = windows.iter().position(|l| *l == "(a left click in A's client area)").unwrap();
            let end = end + windows[end..].iter().position(|l| l.starts_with("(active")).unwrap();
            let ctx = ApiContext::default();
            let mut program = click_program(&ctx, style, ex_style, owned, child);
            program.said.push("(it is shown)".into());
            show_window(&ctx, &mut program, 0x20, show);
            program.active();
            // (In the popup's client area, on its child when it has one.)
            let at = if child { (425, 140) } else { (450, 160) };
            program.said.push("(a left click in it)".into());
            program.click(at.0, at.1, 0);
            program.active();
            program.said.push("(the key X)".into());
            program.key();
            program.said.push("(a right click in it)".into());
            program.click(at.0, at.1, 1);
            program.active();
            program.said.push("(a left click in A's client area)".into());
            program.click(150, 200, 0);
            program.active();
            assert_eq!(program.said, windows[..=end], "{title}");
        }
    }

    /// #895 (the same run): what the window's own answer to
    /// WM_MOUSEACTIVATE does, with WS_EX_NOACTIVATE and without alike.
    /// MA_ACTIVATE (1): activated, and it gets the button.
    /// MA_ACTIVATEANDEAT (2): activated, the press is not given to it
    /// (the release is). MA_NOACTIVATE (3): not activated, it gets the
    /// button, and the keys stay with the active window.
    /// MA_NOACTIVATEANDEAT (4): neither.
    #[test]
    fn a_windows_answer_to_wm_mouseactivate_decides_the_activation_and_the_press() {
        for answer in 1..=4 {
            for (title, ex_style) in [("WS_EX_NOACTIVATE", 0x0800_0080), ("without WS_EX_NOACTIVATE", 0x80)] {
                let windows = oracle_895(&format!(" answer {answer}, {title}:"));
                let ctx = ApiContext::default();
                let mut program = click_program(&ctx, WS_POPUP | 0x0080_0000, ex_style, true, false);
                program.answer = Some(answer);
                show_window(&ctx, &mut program, 0x20, 8);
                program.click(450, 160, 0);
                program.active();
                program.key();
                assert_eq!(program.said, windows, "answer {answer}, {title}");
                let activated = answer < 3;
                assert_eq!(ctx.shared.borrow().gui.active_hwnd, if activated { 0x20 } else { 0x10 });
                assert_eq!(program.said.contains(&"P: WM_LBUTTONDOWN".to_string()), answer % 2 == 1, "eaten by 2 and 4");
            }
        }
    }

    /// "the window" 0x10 (a WS_POPUP, on show, active, with the focus)
    /// and a hidden window 0x20 of `style` (a child of 0x10 with
    /// WS_CHILD), and the program.
    fn order_program(ctx: &ApiContext, style: u32) -> OrderProgram<'_> {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "MirrorProbe".into(), style: WS_POPUP, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
        let parent = if style & WS_CHILD != 0 { 0x10 } else { 0 };
        shared.gui.windows.push(GuestWindow { hwnd: 0x20, class: "MirrorProbe".into(), style, parent, wndproc: PROGRAM_PROC, x: 520, y: 100, width: 200, height: 100, ..Default::default() });
        shared.gui.active_hwnd = 0x10;
        shared.gui.focus_hwnd = 0x10;
        OrderProgram { ctx, memory: crate::win32::nt6::testing::Sparse::new(4), seen: Vec::new() }
    }

    /// theme1080b (#1080, Windows Server 2022 and 2025): SetWindowTheme
    /// on a shown top-level window, maximized as LibreOffice's, changes
    /// its frame (WM_THEMECHANGED, WM_WINDOWPOSCHANGING,
    /// WM_WINDOWPOSCHANGED) and nothing else: no WM_SIZE (the client area
    /// is as large as it was: SWP_NOCLIENTSIZE) and no WM_PAINT after it.
    /// LibreOffice calls it while it paints; a WM_SIZE or a repaint there
    /// made it paint again for ever. A SWP_FRAMECHANGED that does move
    /// the client area still says so and repaints it.
    #[test]
    fn a_frame_change_that_leaves_the_client_area_sends_no_size_and_no_paint() {
        const FRAME_WINDOW: u32 = 0x00CF_0000;
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, FRAME_WINDOW);
        {
            let mut shared = ctx.shared.borrow_mut();
            let w = shared.gui.window_mut(0x20).unwrap();
            w.visible = true;
            w.maximized = true;
        }
        // (Maximized: told its size once.)
        set_window_pos(&ctx, &mut program, 0x20, 0, -8, -8, 1040, 744, 0x14);
        assert_eq!(program.seen.last(), Some(&(0x20, WM_SIZE, 2)));
        program.seen.clear();
        ctx.shared.borrow_mut().gui.window_mut(0x20).unwrap().update = Default::default();
        assert_eq!(crate::win32::uxtheme::set_window_theme(&ctx, &mut program, 0x20, Some("Explorer".into()), None), 0);
        assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x1837)]);
        assert!(ctx.shared.borrow().gui.window(0x20).unwrap().update.is_empty(), "no WM_PAINT to come");
        program.seen.clear();
        assert_eq!(crate::win32::uxtheme::set_window_theme(&ctx, &mut program, 0x20, None, None), 0);
        assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x1837)], "again");
        // Its caption taken away, then SWP_FRAMECHANGED: the client area
        // grew; WM_SIZE (SIZE_MAXIMIZED) and a repaint.
        program.seen.clear();
        ctx.shared.borrow_mut().gui.window_mut(0x20).unwrap().style &= !0x00C0_0000;
        set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 0, 0, 0x37);
        assert_eq!(program.seen.last(), Some(&(0x20, WM_SIZE, 2)));
        assert!(!ctx.shared.borrow().gui.window(0x20).unwrap().update.is_empty(), "repainted");
    }

    /// #860 (Windows Server 2022 and 2025, the MIRROR guest's probes,
    /// run 50366315121): ShowWindow(SW_SHOW) of a hidden top-level
    /// window sends WM_SHOWWINDOW, WM_WINDOWPOSCHANGING 0x0043, the
    /// active window its WM_NCACTIVATE and WM_ACTIVATE 0, then the window
    /// a second WM_WINDOWPOSCHANGING 0x0003, WM_NCACTIVATE and
    /// WM_ACTIVATE 1, the focus, and WM_WINDOWPOSCHANGED 0x1847; an
    /// overlapped one then its first WM_SIZE and WM_MOVE, a WS_POPUP one
    /// none (it got them as it was made).
    #[test]
    fn a_shown_top_level_window_is_activated_before_its_window_pos_changed() {
        for (style, sized) in [(0, true), (FRAME_WINDOW, true), (WS_POPUP, false), (WS_POPUP | WS_CAPTION, false)] {
            let ctx = ApiContext::default();
            let mut program = order_program(&ctx, style);
            show_window(&ctx, &mut program, 0x20, 5);
            let mut expected = vec![
                (0x20, WM_SHOWWINDOW, 1),
                (0x20, WM_WINDOWPOSCHANGING, 0x43),
                (0x10, WM_NCACTIVATE, 0),
                (0x10, WM_ACTIVATE, 0),
                (0x20, WM_WINDOWPOSCHANGING, 0x3),
                (0x20, WM_NCACTIVATE, 1),
                (0x20, WM_ACTIVATE, 1),
                (0x10, WM_KILLFOCUS, 0x20),
                (0x20, WM_SETFOCUS, 0x10),
                (0x20, WM_WINDOWPOSCHANGED, 0x1847),
            ];
            if sized {
                expected.extend([(0x20, WM_SIZE, 0), (0x20, WM_MOVE, 0)]);
            }
            assert_eq!(program.seen, expected, "style {style:#x}");
            // Hidden while active: 0x0083 and 0x1887, its WM_NCACTIVATE
            // and WM_ACTIVATE 0, and the window activated in its place
            // gets WM_WINDOWPOSCHANGING 0x0003 and WM_WINDOWPOSCHANGED
            // 0x1803 before its own.
            program.seen.clear();
            show_window(&ctx, &mut program, 0x20, 0);
            assert_eq!(
                program.seen,
                [
                    (0x20, WM_SHOWWINDOW, 0),
                    (0x20, WM_WINDOWPOSCHANGING, 0x83),
                    (0x20, WM_WINDOWPOSCHANGED, 0x1887),
                    (0x20, WM_NCACTIVATE, 0),
                    (0x20, WM_ACTIVATE, 0),
                    (0x10, WM_WINDOWPOSCHANGING, 0x3),
                    (0x10, WM_WINDOWPOSCHANGED, 0x1803),
                    (0x10, WM_NCACTIVATE, 1),
                    (0x10, WM_ACTIVATE, 1),
                    (0x20, WM_KILLFOCUS, 0x10),
                    (0x10, WM_SETFOCUS, 0x20),
                ],
                "style {style:#x}"
            );
            // Shown again: above the window activated in its place, so
            // WM_WINDOWPOSCHANGED says 0x1843; no WM_SIZE or WM_MOVE.
            program.seen.clear();
            show_window(&ctx, &mut program, 0x20, 5);
            assert_eq!(program.seen.last(), Some(&(0x20, WM_WINDOWPOSCHANGED, 0x1843)), "style {style:#x}");
            assert!(!program.seen.iter().any(|m| matches!(m.1, WM_SIZE | WM_MOVE)), "style {style:#x}");
        }
    }

    /// #860 (run 50366315121): SW_SHOWNA shows without activating:
    /// 0x0053 and 0x1857, then an overlapped window's first WM_SIZE and
    /// WM_MOVE; hidden (it is not the active window) 0x0097 and 0x1897;
    /// ShowWindow(SW_SHOW) then activates it and sends no size or move.
    #[test]
    fn show_na_shows_without_activating() {
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, FRAME_WINDOW);
        show_window(&ctx, &mut program, 0x20, 8);
        assert_eq!(program.seen, [(0x20, WM_SHOWWINDOW, 1), (0x20, WM_WINDOWPOSCHANGING, 0x53), (0x20, WM_WINDOWPOSCHANGED, 0x1857), (0x20, WM_SIZE, 0), (0x20, WM_MOVE, 0)]);
        program.seen.clear();
        show_window(&ctx, &mut program, 0x20, 0);
        assert_eq!(program.seen, [(0x20, WM_SHOWWINDOW, 0), (0x20, WM_WINDOWPOSCHANGING, 0x97), (0x20, WM_WINDOWPOSCHANGED, 0x1897)]);
        program.seen.clear();
        show_window(&ctx, &mut program, 0x20, 5);
        assert_eq!(program.seen.last(), Some(&(0x20, WM_WINDOWPOSCHANGED, 0x1847)), "it was above the active window already");
        assert!(!program.seen.iter().any(|m| matches!(m.1, WM_SIZE | WM_MOVE)));
    }

    /// #860 (run 50366315121): SetWindowPos's SWP_SHOWWINDOW sends no
    /// WM_SHOWWINDOW, WM_SIZE or WM_MOVE (0x0057 and 0x1857 alone); the
    /// window's first ShowWindow would still send its size and move.
    #[test]
    fn set_window_pos_shows_without_show_window_or_a_size() {
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, FRAME_WINDOW);
        set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 0, 0, 0x57);
        assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x57), (0x20, WM_WINDOWPOSCHANGED, 0x1857)]);
        assert!(ctx.shared.borrow().gui.window(0x20).unwrap().visible);
    }

    /// #860 (run 50366315121): a window's first WM_SIZE and WM_MOVE come
    /// as it is made for a child and a WS_POPUP window, when ShowWindow
    /// first shows it for an overlapped one.
    #[test]
    fn the_first_size_and_move_come_at_creation_or_at_the_first_show() {
        assert!(sized_when_made(WS_CHILD));
        assert!(sized_when_made(WS_POPUP));
        assert!(sized_when_made(WS_POPUP | WS_CAPTION));
        assert!(!sized_when_made(0), "WS_OVERLAPPED");
        assert!(!sized_when_made(FRAME_WINDOW));
    }

    /// #860 (run 50366315121): DestroyWindow hides a window on show
    /// before WM_DESTROY and says so: a child gets WM_SHOWWINDOW 0, then
    /// WM_WINDOWPOSCHANGING 0x0097 and WM_WINDOWPOSCHANGED 0x1897 (after
    /// its parent's WM_PARENTNOTIFY); a hidden one goes without them.
    #[test]
    fn destroy_window_hides_a_shown_child_first() {
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, WS_CHILD);
        ctx.shared.borrow_mut().gui.window_mut(0x20).unwrap().visible = true;
        destroy_window(&ctx, &mut program, 0x20);
        assert_eq!(
            program.seen,
            [(0x10, WM_PARENTNOTIFY, WM_DESTROY), (0x20, WM_SHOWWINDOW, 0), (0x20, WM_WINDOWPOSCHANGING, 0x97), (0x20, WM_WINDOWPOSCHANGED, 0x1897), (0x20, WM_DESTROY, 0), (0x20, WM_NCDESTROY, 0)]
        );
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, WS_CHILD);
        destroy_window(&ctx, &mut program, 0x20);
        assert_eq!(program.seen, [(0x10, WM_PARENTNOTIFY, WM_DESTROY), (0x20, WM_DESTROY, 0), (0x20, WM_NCDESTROY, 0)]);
    }

    /// #860 (run 50366315121): the children of a window being destroyed
    /// are not told they are hidden (the window is, by then): WM_DESTROY
    /// alone, after their parent's.
    #[test]
    fn the_children_of_a_destroyed_window_are_not_told_they_are_hidden() {
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, FRAME_WINDOW);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.window_mut(0x20).unwrap().visible = true;
            shared.gui.windows.push(GuestWindow { hwnd: 0x30, class: "MirrorProbe".into(), style: WS_CHILD, parent: 0x20, wndproc: PROGRAM_PROC, visible: true, x: 10, y: 10, width: 80, height: 24, ..Default::default() });
        }
        destroy_window(&ctx, &mut program, 0x20);
        let child: Vec<u32> = program.seen.iter().filter(|m| m.0 == 0x30).map(|m| m.1).collect();
        assert_eq!(child, [WM_DESTROY, WM_NCDESTROY]);
        let top: Vec<(u32, u32)> = program.seen.iter().filter(|m| m.0 == 0x20 && matches!(m.1, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED)).map(|m| (m.1, m.2)).collect();
        assert_eq!(top, [(WM_WINDOWPOSCHANGING, 0x97), (WM_WINDOWPOSCHANGED, 0x1897)]);
    }

    /// #860 (run 50366315121): a hidden top-level window that is the
    /// active one already (a modeless dialog made hidden) is shown with
    /// 0x0057 and 0x1857 and no activation.
    #[test]
    fn a_hidden_active_window_is_shown_without_activation() {
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, WS_POPUP | WS_CAPTION);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.active_hwnd = 0x20;
            shared.gui.windows.swap(0, 1);
        }
        show_window(&ctx, &mut program, 0x20, 5);
        assert_eq!(program.seen, [(0x20, WM_SHOWWINDOW, 1), (0x20, WM_WINDOWPOSCHANGING, 0x57), (0x20, WM_WINDOWPOSCHANGED, 0x1857)]);
        // It is above the other window from then on.
        assert_eq!(ctx.shared.borrow().gui.windows.last().map(|w| w.hwnd), Some(0x20));
    }

    /// #860 (run 50366315121): DestroyWindow of the active top-level
    /// window: WM_WINDOWPOSCHANGING 0x0097 and WM_WINDOWPOSCHANGED 0x1897
    /// (no WM_SHOWWINDOW), then the activation goes on (its
    /// WM_NCACTIVATE and WM_ACTIVATE 0; the other window's
    /// WM_WINDOWPOSCHANGING 0x0003, WM_WINDOWPOSCHANGED 0x1803,
    /// WM_NCACTIVATE and WM_ACTIVATE 1; the focus), and only then
    /// WM_DESTROY and WM_NCDESTROY.
    #[test]
    fn destroy_window_hides_the_active_window_and_passes_the_activation_on_first() {
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, FRAME_WINDOW);
        show_window(&ctx, &mut program, 0x20, 5);
        program.seen.clear();
        destroy_window(&ctx, &mut program, 0x20);
        assert_eq!(
            program.seen,
            [
                (0x20, WM_WINDOWPOSCHANGING, 0x97),
                (0x20, WM_WINDOWPOSCHANGED, 0x1897),
                (0x20, WM_NCACTIVATE, 0),
                (0x20, WM_ACTIVATE, 0),
                (0x10, WM_WINDOWPOSCHANGING, 0x3),
                (0x10, WM_WINDOWPOSCHANGED, 0x1803),
                (0x10, WM_NCACTIVATE, 1),
                (0x10, WM_ACTIVATE, 1),
                (0x20, WM_KILLFOCUS, 0x10),
                (0x10, WM_SETFOCUS, 0x20),
                (0x20, WM_DESTROY, 0),
                (0x20, WM_NCDESTROY, 0),
            ]
        );
        assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0x10);
    }

    /// The lines of one section of the #882 measurement (testdata/
    /// frame883-windows.txt, windows-oracle run 50393678413): those
    /// between the line `title` and the next line that is not a message.
    fn oracle_882(title: &str) -> Vec<&'static str> {
        const ORACLE: &str = include_str!("testdata/frame883-windows.txt");
        let mut lines = ORACLE.lines().skip_while(|l| l.trim_start() != title);
        assert!(lines.next().is_some(), "no section {title:?}");
        lines.take_while(|l| l.starts_with("  ")).map(|l| l.trim()).filter(|l| !l.starts_with('(')).collect()
    }

    /// #882: DestroyWindow sends WM_DESTROY to the window and then to
    /// every window inside it (a parent before its children, the child
    /// made last first), then WM_NCDESTROY to each, children before
    /// parents; the windows inside are not told they are hidden and their
    /// parents get no WM_PARENTNOTIFY. Windows: T, H, C, G then H, G, C,
    /// T for T with a child C (which has a child G) and a hidden child H
    /// made after C.
    #[test]
    fn a_destroyed_windows_children_get_wm_destroy_first_and_wm_ncdestroy_after() {
        let windows = oracle_882("(C and G made again) a WS_POPUP owned by T (O) made visible, then DestroyWindow(T):");
        let tail: Vec<&str> = windows.iter().copied().skip_while(|l| *l != "T: WM_DESTROY").collect();
        assert_eq!(tail, ["T: WM_DESTROY", "H: WM_DESTROY", "C: WM_DESTROY", "G: WM_DESTROY", "H: WM_NCDESTROY", "G: WM_NCDESTROY", "C: WM_NCDESTROY", "T: WM_NCDESTROY"]);
        let (t, c, h, g) = (0x20, 0x30, 0x40, 0x50);
        let family = |ctx: &ApiContext| {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.window_mut(t).unwrap().visible = true;
            let child = |hwnd: u32, parent: u32, visible: bool| GuestWindow { hwnd, class: "MirrorProbe".into(), style: WS_CHILD, parent, wndproc: PROGRAM_PROC, visible, x: 10, y: 10, width: 80, height: 24, ..Default::default() };
            shared.gui.windows.extend([child(c, t, true), child(h, t, false), child(g, c, true)]);
        };
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, FRAME_WINDOW);
        family(&ctx);
        destroy_window(&ctx, &mut program, t);
        let ends: Vec<(u32, u32)> = program.seen.iter().filter(|m| matches!(m.1, WM_DESTROY | WM_NCDESTROY | WM_PARENTNOTIFY | WM_SHOWWINDOW)).map(|m| (m.0, m.1)).collect();
        assert_eq!(ends, [(t, WM_DESTROY), (h, WM_DESTROY), (c, WM_DESTROY), (g, WM_DESTROY), (h, WM_NCDESTROY), (g, WM_NCDESTROY), (c, WM_NCDESTROY), (t, WM_NCDESTROY)]);
        assert!(!program.seen.iter().any(|m| [c, h, g].contains(&m.0) && matches!(m.1, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED)), "the children are not told they are hidden");
        assert!(ctx.shared.borrow().gui.windows.iter().all(|w| w.hwnd == 0x10), "all four are gone");
        // A child destroyed by itself: its parent is told first, it is
        // hidden, then it and its own child go the same way.
        assert_eq!(
            oracle_882("(G made again) DestroyWindow(C):")[..8],
            ["T: WM_PARENTNOTIFY 0002", "C: WM_SHOWWINDOW 0", "C: WM_WINDOWPOSCHANGING flags 0097", "C: WM_WINDOWPOSCHANGED flags 1897", "C: WM_DESTROY", "G: WM_DESTROY", "G: WM_NCDESTROY", "C: WM_NCDESTROY"]
        );
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, FRAME_WINDOW);
        family(&ctx);
        destroy_window(&ctx, &mut program, c);
        assert_eq!(
            program.seen,
            [(t, WM_PARENTNOTIFY, WM_DESTROY), (c, WM_SHOWWINDOW, 0), (c, WM_WINDOWPOSCHANGING, 0x97), (c, WM_WINDOWPOSCHANGED, 0x1897), (c, WM_DESTROY, 0), (g, WM_DESTROY, 0), (g, WM_NCDESTROY, 0), (c, WM_NCDESTROY, 0)]
        );
    }

    /// #882: a child inside a hidden window gets WM_SHOWWINDOW alone when
    /// it is shown or hidden (ShowWindow, or made WS_VISIBLE), no
    /// WM_WINDOWPOSCHANGING or WM_WINDOWPOSCHANGED; and a window nobody
    /// sees that is moved has SWP_NOREDRAW added in its
    /// WM_WINDOWPOSCHANGED (0x001c for a MoveWindow's 0x0014).
    #[test]
    fn a_child_in_a_hidden_window_is_shown_with_wm_showwindow_alone_and_moved_with_noredraw() {
        assert_eq!(oracle_882("ShowWindow(C, SW_SHOW) in the hidden T:"), ["C: WM_SHOWWINDOW 1"]);
        assert_eq!(oracle_882("ShowWindow(C, SW_HIDE):"), ["C: WM_SHOWWINDOW 0"]);
        for section in ["a hidden WS_OVERLAPPEDWINDOW (T), MoveWindow to 110,300, 260 x 150:", "MoveWindow of the visible child of the hidden T:"] {
            let lines = oracle_882(section);
            assert_eq!(lines[lines.len() - 2..].iter().map(|l| &l[3..]).collect::<Vec<_>>(), ["WM_WINDOWPOSCHANGING flags 0014", "WM_WINDOWPOSCHANGED flags 001c"], "{section}");
        }
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, FRAME_WINDOW);
        let (t, c) = (0x20, 0x30);
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: c, class: "MirrorProbe".into(), style: WS_CHILD, parent: t, wndproc: PROGRAM_PROC, x: 10, y: 10, width: 80, height: 24, ..Default::default() });
        let pos = |program: &OrderProgram| program.seen.iter().filter(|m| matches!(m.1, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED | WM_SHOWWINDOW)).copied().collect::<Vec<_>>();
        // The hidden top-level window, moved and sized.
        set_window_pos(&ctx, &mut program, t, 0, 110, 300, 260, 150, 0x14);
        assert_eq!(pos(&program), [(t, WM_WINDOWPOSCHANGING, 0x14), (t, WM_WINDOWPOSCHANGED, 0x1c)]);
        program.seen.clear();
        // Its hidden child, moved and sized.
        set_window_pos(&ctx, &mut program, c, 0, 12, 10, 90, 24, 0x14);
        assert_eq!(pos(&program), [(c, WM_WINDOWPOSCHANGING, 0x14), (c, WM_WINDOWPOSCHANGED, 0x1c)]);
        program.seen.clear();
        // The child shown in the hidden window, moved, and hidden.
        show_window(&ctx, &mut program, c, 5);
        assert_eq!(program.seen, [(c, WM_SHOWWINDOW, 1)]);
        assert!(ctx.shared.borrow().gui.window(c).unwrap().visible);
        program.seen.clear();
        set_window_pos(&ctx, &mut program, c, 0, 10, 10, 80, 24, 0x14);
        assert_eq!(pos(&program), [(c, WM_WINDOWPOSCHANGING, 0x14), (c, WM_WINDOWPOSCHANGED, 0x1c)]);
        program.seen.clear();
        show_window(&ctx, &mut program, c, 0);
        assert_eq!(program.seen, [(c, WM_SHOWWINDOW, 0)]);
        program.seen.clear();
        // In a window on show it is told as before, and moved without
        // SWP_NOREDRAW.
        ctx.shared.borrow_mut().gui.window_mut(t).unwrap().visible = true;
        show_window(&ctx, &mut program, c, 5);
        assert_eq!(program.seen, [(c, WM_SHOWWINDOW, 1), (c, WM_WINDOWPOSCHANGING, 0x57), (c, WM_WINDOWPOSCHANGED, 0x1857)]);
        program.seen.clear();
        set_window_pos(&ctx, &mut program, c, 0, 12, 10, 90, 24, 0x14);
        assert_eq!(pos(&program), [(c, WM_WINDOWPOSCHANGING, 0x14), (c, WM_WINDOWPOSCHANGED, 0x14)]);
    }

    /// #882: SetActiveWindow, SetForegroundWindow, SetFocus of a window in
    /// another top-level window and a click activate alike: the active
    /// window's WM_NCACTIVATE and WM_ACTIVATE 0, then the new one's
    /// WM_WINDOWPOSCHANGING 0x0003, WM_WINDOWPOSCHANGED 0x1803 (if it
    /// came above another window), WM_NCACTIVATE, WM_ACTIVATE, and the
    /// focus.
    #[test]
    fn an_activation_by_a_call_tells_the_window_its_place_first() {
        let want = ["A: WM_NCACTIVATE 0", "A: WM_ACTIVATE 0 (minimized 0) other \"B\"", "B: WM_WINDOWPOSCHANGING flags 0003", "B: WM_WINDOWPOSCHANGED flags 1803", "B: WM_NCACTIVATE 1", "B: WM_ACTIVATE 1 (minimized 0) other \"A\"", "A: WM_KILLFOCUS", "B: WM_SETFOCUS"];
        assert_eq!(oracle_882("SetActiveWindow(B):"), want);
        let swapped = ["B: WM_NCACTIVATE 0", "B: WM_ACTIVATE 0 (minimized 0) other \"A\"", "A: WM_WINDOWPOSCHANGING flags 0003", "A: WM_WINDOWPOSCHANGED flags 1803", "A: WM_NCACTIVATE 1", "A: WM_ACTIVATE 1 (minimized 0) other \"B\"", "B: WM_KILLFOCUS", "A: WM_SETFOCUS"];
        assert_eq!(oracle_882("SetForegroundWindow(A):"), swapped);
        assert_eq!(oracle_882("SetActiveWindow(B) again:"), [""; 0]);
        let (a, b) = (0x10, 0x20);
        let expected = |changed: bool| {
            let mut all = vec![(a, WM_NCACTIVATE, 0), (a, WM_ACTIVATE, 0), (b, WM_WINDOWPOSCHANGING, 0x3), (b, WM_WINDOWPOSCHANGED, 0x1803), (b, WM_NCACTIVATE, 1), (b, WM_ACTIVATE, 1), (a, WM_KILLFOCUS, b), (b, WM_SETFOCUS, a)];
            if !changed {
                all.remove(3);
            }
            all
        };
        // SetForegroundWindow follows the foreground rules, and there is
        // one foreground for every test of the binary: a process another
        // test runs and that has it would make the call a refusal (the
        // button flashes, nothing is sent), now and then in a full run
        // (#1025). This test's process is one the kernel knows and has
        // the foreground while it holds the turn, as the user had picked
        // its window.
        let _turn = crate::win32::foreground::TEST_FOREGROUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for name in ["SetActiveWindow", "SetForegroundWindow", "SetFocus"] {
            let ctx = own_process();
            crate::win32::foreground::set_by_user(ctx.shared.borrow().pid, a);
            let mut program = order_program(&ctx, FRAME_WINDOW);
            {
                // B on show, behind A.
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.window_mut(b).unwrap().visible = true;
                shared.gui.windows.swap(0, 1);
            }
            dispatch(&ctx, &mut program, &ImportName::ByName(name.into()), &[b], 0).unwrap();
            assert_eq!(program.seen, expected(true), "{name}");
            assert_eq!(ctx.shared.borrow().gui.windows.last().map(|w| w.hwnd), Some(b), "{name}: in front");
            program.seen.clear();
            dispatch(&ctx, &mut program, &ImportName::ByName(name.into()), &[b], 0).unwrap();
            assert_eq!(program.seen, [], "{name} again");
            end_process(&ctx);
        }
        // In front already (SetWindowPos(HWND_TOP, SWP_NOACTIVATE) before
        // SetFocus(B's child) on Windows): no WM_WINDOWPOSCHANGED.
        let lines = oracle_882("SetFocus(B's child):");
        assert_eq!(lines[2..4], ["B: WM_WINDOWPOSCHANGING flags 0003", "B: WM_NCACTIVATE 1"]);
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, FRAME_WINDOW);
        ctx.shared.borrow_mut().gui.window_mut(b).unwrap().visible = true;
        activate(&ctx, &mut program, b, 1);
        assert_eq!(program.seen, expected(false));
    }

    /// #882: a modeless dialog made hidden is activated as it is made
    /// (its first control takes the focus): WM_WINDOWPOSCHANGING 0x0003
    /// and no WM_WINDOWPOSCHANGED, hidden as it is; ShowWindow then shows
    /// it as a child is shown, 0x0057 and 0x1857, with no activation.
    #[test]
    fn a_hidden_windows_control_taking_the_focus_activates_it_hidden() {
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, WS_POPUP | WS_CAPTION);
        let (dialog, control) = (0x20, 0x30);
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: control, class: "MirrorProbe".into(), style: WS_CHILD, parent: dialog, wndproc: PROGRAM_PROC, visible: true, x: 10, y: 10, width: 80, height: 24, ..Default::default() });
        set_focus(&ctx, &mut program, control);
        let of_dialog: Vec<(u32, u32)> = program.seen.iter().filter(|m| m.0 == dialog && matches!(m.1, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED | WM_NCACTIVATE | WM_ACTIVATE)).map(|m| (m.1, m.2)).collect();
        assert_eq!(of_dialog, [(WM_WINDOWPOSCHANGING, 0x3), (WM_NCACTIVATE, 1), (WM_ACTIVATE, 1)]);
        assert_eq!((ctx.shared.borrow().gui.active_hwnd, ctx.shared.borrow().gui.focus_hwnd), (dialog, control));
        program.seen.clear();
        show_window(&ctx, &mut program, dialog, 5);
        assert_eq!(program.seen, [(dialog, WM_SHOWWINDOW, 1), (dialog, WM_WINDOWPOSCHANGING, 0x57), (dialog, WM_WINDOWPOSCHANGED, 0x1857)]);
    }

    /// #882: a press on a child tells the child's parent first
    /// (WM_PARENTNOTIFY with the button's message), then asks the child
    /// (WM_MOUSEACTIVATE, which DefWindowProc passes to the parent), in
    /// the active window too; in another window it then activates it
    /// (WM_ACTIVATE 2: by a click).
    #[test]
    fn a_press_tells_the_parent_asks_for_the_activation_and_activates() {
        assert_eq!(
            oracle_882("a click in A's child again (A is active):"),
            ["A: WM_PARENTNOTIFY 0201", "A's child: WM_MOUSEACTIVATE hit 1 message 0201", "A: WM_MOUSEACTIVATE hit 1 message 0201", "A's child: WM_LBUTTONDOWN", "A's child: WM_LBUTTONUP"]
        );
        let lines = oracle_882("a click in A's child:");
        assert_eq!(lines[..3], ["A: WM_PARENTNOTIFY 0201", "A's child: WM_MOUSEACTIVATE hit 1 message 0201", "A: WM_MOUSEACTIVATE hit 1 message 0201"]);
        assert_eq!(lines[3..11], ["B: WM_NCACTIVATE 0", "B: WM_ACTIVATE 0 (minimized 0) other \"A\"", "A: WM_WINDOWPOSCHANGING flags 0003", "A: WM_WINDOWPOSCHANGED flags 1803", "A: WM_NCACTIVATE 1", "A: WM_ACTIVATE 2 (minimized 0) other \"B\"", "B: WM_KILLFOCUS", "A: WM_SETFOCUS"]);
        // B (0x10, active, 100,100 400 x 300) and A (0x20 at 520,100,
        // 200 x 100, behind it) with a child at 10,10, 80 x 24.
        let ctx = ApiContext::default();
        let mut program = Program::default();
        let (b, a, child) = (0x10, 0x20, 0x30);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.screen = (1024, 768);
            let window = |hwnd: u32, parent: u32, style: u32, x: i32, y: i32, width: i32, height: i32| GuestWindow { hwnd, parent, style, wndproc: PROGRAM_PROC, visible: true, x, y, width, height, ..Default::default() };
            shared.gui.windows.extend([window(a, 0, WS_POPUP, 520, 100, 200, 100), window(child, a, WS_CHILD, 10, 10, 80, 24), window(b, 0, WS_POPUP, 100, 100, 400, 300)]);
            shared.gui.active_hwnd = b;
            shared.gui.focus_hwnd = b;
        }
        let press = RawInput::Button { x: 540, y: 115, button: 0, down: true };
        assert!(route_input(&ctx, &mut program, press));
        let sent: Vec<(u32, u32, u32)> = program.sent.iter().filter(|m| !matches!(m.1, WM_NCHITTEST | WM_SETCURSOR | WM_GETTEXT)).map(|&(hwnd, message, wparam, _)| (hwnd, message, wparam & 0xFFFF)).collect();
        let place = program.sent.iter().find(|m| m.1 == WM_PARENTNOTIFY).map(|m| (lo(m.3), hi(m.3)));
        assert_eq!(place, Some((20, 15)), "the pointer's place in the parent");
        assert_eq!(
            sent,
            [
                (a, WM_PARENTNOTIFY, WM_LBUTTONDOWN),
                (child, WM_MOUSEACTIVATE, a),
                (b, WM_NCACTIVATE, 0),
                (b, WM_ACTIVATE, 0),
                (a, WM_WINDOWPOSCHANGING, 0),
                (a, WM_WINDOWPOSCHANGED, 0),
                (a, WM_NCACTIVATE, 1),
                (a, WM_ACTIVATE, 2),
                (b, WM_KILLFOCUS, a),
                (a, WM_SETFOCUS, b),
            ]
        );
        // Again, A active now: the two alone.
        program.sent.clear();
        assert!(route_input(&ctx, &mut program, RawInput::Button { x: 540, y: 115, button: 0, down: false }));
        take_all(&ctx, &mut program);
        program.sent.clear();
        assert!(route_input(&ctx, &mut program, press));
        let sent: Vec<(u32, u32)> = program.sent.iter().filter(|m| !matches!(m.1, WM_NCHITTEST | WM_SETCURSOR)).map(|&(hwnd, message, ..)| (hwnd, message)).collect();
        assert_eq!(sent, [(a, WM_PARENTNOTIFY), (child, WM_MOUSEACTIVATE)]);
    }

    /// #860 (run 50366315121): a window on show with an owned popup on
    /// show: the owner is hidden (and told) before its popup is
    /// destroyed, and gets WM_DESTROY after the popup's WM_NCDESTROY.
    #[test]
    fn an_owner_is_hidden_before_its_popup_is_destroyed() {
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, WS_POPUP);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.window_mut(0x20).unwrap().visible = true;
            shared.gui.windows.push(GuestWindow { hwnd: 0x30, class: "MirrorProbe".into(), style: WS_POPUP, owner: 0x20, wndproc: PROGRAM_PROC, visible: true, x: 540, y: 120, width: 100, height: 50, ..Default::default() });
        }
        destroy_window(&ctx, &mut program, 0x20);
        let of = |hwnd: u32| program.seen.iter().filter(|m| m.0 == hwnd || m.0 == 0x30).map(|m| (m.0, m.1)).filter(|m| matches!(m.1, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED | WM_DESTROY | WM_NCDESTROY)).collect::<Vec<_>>();
        assert_eq!(
            of(0x20),
            [
                (0x20, WM_WINDOWPOSCHANGING),
                (0x20, WM_WINDOWPOSCHANGED),
                (0x30, WM_WINDOWPOSCHANGING),
                (0x30, WM_WINDOWPOSCHANGED),
                (0x30, WM_DESTROY),
                (0x30, WM_NCDESTROY),
                (0x20, WM_DESTROY),
                (0x20, WM_NCDESTROY),
            ]
        );
    }

    const FRAME_WINDOW: u32 = 0x00CF_0000;

    fn framed_window(ctx: &ApiContext) {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "MozillaWindowClass".into(), style: FRAME_WINDOW, wndproc: PROGRAM_PROC, visible: true, x: 50, y: 40, width: 800, height: 600, ..Default::default() });
        shared.gui.active_hwnd = 0x10;
    }

    /// The messages of `sent` that `minimize_and_restore` tests look at.
    fn window_state_messages(sent: &[(u32, u32, u32, (bool, bool), u32)]) -> Vec<(u32, u32, (bool, bool))> {
        sent.iter()
            .filter(|m| matches!(m.1, WM_QUERYOPEN | WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED | WM_SIZE | WM_SYSCOMMAND))
            .map(|m| (m.1, m.2, m.3))
            .collect()
    }

    #[test]
    fn a_window_minimized_and_restored_hears_its_frame_change_and_size_as_on_windows() {
        // #683: Firefox reads its size mode from GetWindowPlacement when
        // WM_WINDOWPOSCHANGED says SWP_FRAMECHANGED (nsWindow::
        // OnWindowPosChanged); it stops presenting while minimized and
        // starts again only once a restore tells it so. ShowWindow's
        // minimize and restore go through SetWindowPos with the frame
        // changed, as Windows' (and Wine's WINPOS_ShowWindow) do.
        let ctx = ApiContext::default();
        framed_window(&ctx);
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
        show_window(&ctx, &mut program, 0x10, 6);
        let minimized = (true, false);
        assert_eq!(
            window_state_messages(&program.sent),
            [(WM_WINDOWPOSCHANGING, 0, minimized), (WM_WINDOWPOSCHANGED, 0, minimized), (WM_SIZE, 1, minimized)]
        );
        let changed = program.sent.iter().find(|m| m.1 == WM_WINDOWPOSCHANGED).unwrap().4;
        assert_eq!(changed & 0x37, 0x37, "SWP_NOSIZE|NOMOVE|NOZORDER|NOACTIVATE|FRAMECHANGED: {changed:#x}");
        let size = program.sent.iter().find(|m| m.1 == WM_SIZE).map(|m| m.2);
        assert_eq!(size, Some(1), "SIZE_MINIMIZED");
        // Restored: asked first, then the frame changes back, SIZE_RESTORED
        // with the client size, and the whole window is to be painted.
        program.sent.clear();
        ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().update = Default::default();
        show_window(&ctx, &mut program, 0x10, 9);
        let normal = (false, false);
        assert_eq!(
            window_state_messages(&program.sent),
            [(WM_QUERYOPEN, 0, minimized), (WM_WINDOWPOSCHANGING, 0, normal), (WM_WINDOWPOSCHANGED, 0, normal), (WM_SIZE, 0, normal)]
        );
        let changed = program.sent.iter().find(|m| m.1 == WM_WINDOWPOSCHANGED).unwrap().4;
        assert_eq!(changed & 0x20, 0x20, "SWP_FRAMECHANGED");
        assert_eq!(changed & 0x10, 0, "not SWP_NOACTIVATE: Firefox ignores a frame change of a minimized window that is not activated");
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(0x10).unwrap();
        assert_eq!(window.update.bounds(), Rect::new(0, 0, client_size(window).0, client_size(window).1), "the whole client area is repainted");
        assert_eq!(shared.gui.active_hwnd, 0x10, "activated");
    }

    #[test]
    fn the_size_minimized_window_has_no_client_area() {
        let ctx = ApiContext::default();
        framed_window(&ctx);
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
        show_window(&ctx, &mut program, 0x10, 2);
        let size: Vec<_> = program.sent.iter().filter(|m| m.1 == WM_SIZE).map(|m| m.2).collect();
        assert_eq!(size, [1]);
        // WM_SIZE's lparam: not in the record; DefWindowProc sends 0 x 0.
        let mut plain = Program::default();
        ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().minimized = true;
        def_window_proc(&ctx, &mut plain, 0x10, WM_WINDOWPOSCHANGED, 0, 0);
        let wp = scratch(&ctx, 48);
        crate::win32::x64::View::new(&mut plain, &crate::win32::x64::WINDOWPOS, wp).set(&mut plain, 6, 0x37);
        def_window_proc(&ctx, &mut plain, 0x10, WM_WINDOWPOSCHANGED, 0, wp);
        assert_eq!(plain.sent, [(0x10, WM_SIZE, 1, 0)]);
    }

    #[test]
    fn a_window_minimized_from_maximized_is_restored_maximized() {
        let ctx = ApiContext::default();
        framed_window(&ctx);
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
        show_window(&ctx, &mut program, 0x10, 3);
        let maximized_rect = ctx.shared.borrow().gui.window(0x10).map(|w| (w.x, w.y, w.width, w.height));
        show_window(&ctx, &mut program, 0x10, 6);
        program.sent.clear();
        show_window(&ctx, &mut program, 0x10, 9);
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(0x10).unwrap();
        assert!(window.maximized && !window.minimized);
        assert_eq!(Some((window.x, window.y, window.width, window.height)), maximized_rect);
        drop(shared);
        let size: Vec<_> = program.sent.iter().filter(|m| m.1 == WM_SIZE).map(|m| m.2).collect();
        assert_eq!(size, [2], "SIZE_MAXIMIZED");
        // Restored again from maximized: its size from before.
        show_window(&ctx, &mut program, 0x10, 9);
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(0x10).unwrap();
        assert!(!window.maximized);
        assert_eq!((window.x, window.y, window.width, window.height), (50, 40, 800, 600));
    }

    #[test]
    fn a_window_that_refuses_wm_queryopen_stays_minimized() {
        let ctx = ApiContext::default();
        framed_window(&ctx);
        ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().minimized = true;
        // Program answers 0 to everything: it refuses.
        let mut program = Program::default();
        show_window(&ctx, &mut program, 0x10, 9);
        assert_eq!(program.sent.iter().map(|m| m.1).collect::<Vec<_>>(), [WM_QUERYOPEN]);
        assert!(ctx.shared.borrow().gui.window(0x10).unwrap().minimized);
    }

    #[test]
    fn the_taskbar_restores_a_minimized_window_with_sc_restore() {
        // #683: Windows' taskbar sends WM_SYSCOMMAND SC_RESTORE to a
        // minimized window it brings back; DefWindowProc restores it.
        let ctx = ApiContext::default();
        framed_window(&ctx);
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
        show_window(&ctx, &mut program, 0x10, 6);
        program.sent.clear();
        activate_from_taskbar(&mut ctx.shared.borrow_mut().gui, 0x10);
        // The pending activation is handled before any message is taken.
        let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
        let messages = window_state_messages(&program.sent);
        assert_eq!(messages.first(), Some(&(WM_SYSCOMMAND, 0xF120, (true, false))), "{messages:x?}");
        assert!(messages.contains(&(WM_SIZE, 0, (false, false))), "{messages:x?}");
        let shared = ctx.shared.borrow();
        assert!(!shared.gui.window(0x10).unwrap().minimized);
        assert_eq!(shared.gui.active_hwnd, 0x10);
    }

    #[test]
    fn a_window_is_restored_from_the_taskbar_on_its_own_thread() {
        // #683: Firefox's other threads pump messages too. The taskbar's
        // restore taken by one of them ran the main window's procedure on
        // it, and Gecko crashed (nsThread::DispatchToQueue on a thread
        // that was not the main one).
        let ctx = ApiContext::default();
        framed_window(&ctx);
        ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().thread = 1;
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 1 };
        show_window(&ctx, &mut program, 0x10, 6);
        activate_from_taskbar(&mut ctx.shared.borrow_mut().gui, 0x10);
        program.thread = 2;
        // The pending activation is handled before any message is taken.
        let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
        assert!(ctx.shared.borrow().gui.window(0x10).unwrap().minimized, "another thread leaves it");
        assert_eq!(ctx.shared.borrow().gui.pending_activate, Some(0x10));
        // Its own thread, waiting in MsgWaitForMultipleObjects as
        // Firefox's main thread does when idle, wakes for it; another does not.
        assert!(messages_for(&ctx.shared.borrow().gui, 0, 1));
        assert!(!messages_for(&ctx.shared.borrow().gui, 0, 2));
        assert!(messages_for_filter(&ctx.shared.borrow().gui, 0, 1, MessageFilter::default()));
        program.thread = 1;
        // The pending activation is handled before any message is taken.
        let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
        assert!(!ctx.shared.borrow().gui.window(0x10).unwrap().minimized);
        assert_eq!(ctx.shared.borrow().gui.pending_activate, None);
    }

    #[test]
    fn a_window_hears_its_program_lost_the_foreground_on_its_own_thread() {
        // #713: a drop of Firefox's picture on the desktop or into another
        // program gives that one the foreground. The deactivation taken by
        // whichever of Firefox's threads pumped first ran the main
        // window's WM_ACTIVATE and WM_KILLFOCUS on it: Gecko stopped on
        // MOZ_RELEASE_ASSERT(NS_IsMainThread()), or later crashed in
        // nsThread::DispatchToQueue (a thread without an event queue).
        let ctx = ApiContext::default();
        framed_window(&ctx);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.window_mut(0x10).unwrap().thread = 1;
            shared.gui.focus_hwnd = 0x10;
            shared.gui.pending_deactivate = true;
        }
        // Another thread of the program, pumping messages (it asserts
        // each window procedure runs on its window's thread): it leaves it.
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 2 };
        let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
        assert!(program.sent.is_empty(), "{:x?}", program.sent);
        assert!(ctx.shared.borrow().gui.pending_deactivate);
        assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0x10);
        // The window's thread, idle in MsgWaitForMultipleObjects as
        // Firefox's main thread is, wakes for it; another one does not.
        assert!(deactivation_waits_for(&ctx.shared.borrow().gui, 1));
        assert!(!deactivation_waits_for(&ctx.shared.borrow().gui, 2));
        assert!(messages_for(&ctx.shared.borrow().gui, 0, 1));
        assert!(!messages_for(&ctx.shared.borrow().gui, 0, 2));
        assert!(messages_for_filter(&ctx.shared.borrow().gui, 0, 1, MessageFilter::default()));
        assert!(!messages_for_filter(&ctx.shared.borrow().gui, 0, 2, MessageFilter::default()));
        // Its own thread takes it: the window is inactive and loses the focus.
        program.thread = 1;
        let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
        let heard: Vec<u32> = program.sent.iter().map(|m| m.1).collect();
        assert_eq!(heard.iter().filter(|&&m| matches!(m, WM_NCACTIVATE | WM_ACTIVATE | WM_ACTIVATEAPP | WM_KILLFOCUS)).copied().collect::<Vec<_>>(), [WM_NCACTIVATE, WM_ACTIVATE, WM_ACTIVATEAPP, WM_KILLFOCUS]);
        let shared = ctx.shared.borrow();
        assert!(!shared.gui.pending_deactivate);
        assert_eq!((shared.gui.active_hwnd, shared.gui.focus_hwnd), (0, 0));
    }

    #[test]
    fn a_deactivation_with_no_active_window_is_any_threads() {
        // Nothing to tell (the active window went meanwhile): whichever
        // thread looks clears it, and nobody waits for it for good.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.pending_deactivate = true;
        assert!(deactivation_waits_for(&ctx.shared.borrow().gui, 7));
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 7 };
        let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
        assert!(!ctx.shared.borrow().gui.pending_deactivate);
        assert!(program.sent.is_empty());
    }

    /// Every message waiting for the program, in the order it takes them.
    fn take_all(ctx: &ApiContext, memory: &mut Program) -> Vec<(u32, u32, u32, u32)> {
        let mut taken = Vec::new();
        while let Some(m) = fetch_message(ctx, memory, 0, 0, 0, true, false) {
            taken.push((m.hwnd, m.message, m.wparam, m.lparam));
        }
        taken
    }

    /// A main window 0x10 of class `class` with a child 0x12 (an editor)
    /// that has the focus; both the program's.
    fn main_window_with_editor(ctx: &ApiContext, class_style: u32) {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.classes.push(crate::win32::GuestClass { name: "Main".into(), style: class_style, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "Main".into(), wndproc: PROGRAM_PROC, visible: true, width: 400, height: 300, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x12, parent: 0x10, class: "Scintilla".into(), style: WS_CHILD, wndproc: PROGRAM_PROC, visible: true, ..Default::default() });
        shared.gui.active_hwnd = 0x10;
        shared.gui.focus_hwnd = 0x12;
    }

    #[test]
    fn alt_f4_on_a_focused_child_closes_its_top_level_window() {
        // #55: Notepad++'s focus is its Scintilla editor, which hands
        // WM_SYSKEYDOWN to DefWindowProc. SC_CLOSE must go to the
        // top-level window (posted, lParam 0), never to the child: a
        // child's WM_CLOSE would destroy the editor under the program.
        let ctx = ApiContext::default();
        let mut program = Program::default();
        main_window_with_editor(&ctx, 0);
        for (vk, down) in [(0x12, true), (0x73, true), (0x73, false), (0x12, false)] {
            ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
        }
        // Alt and F4 down: WM_SYSKEYDOWN, Alt's context bit (29) set and
        // each key's scan code (0x38, 0x3E) in bits 16-23.
        let first = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
        assert_eq!((first.hwnd, first.message, first.wparam, first.lparam), (0x12, WM_SYSKEYDOWN, 0x12, 0x2038_0001));
        def_window_proc(&ctx, &mut program, 0x12, first.message, first.wparam, first.lparam);
        let f4 = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
        assert_eq!((f4.hwnd, f4.message, f4.wparam, f4.lparam), (0x12, WM_SYSKEYDOWN, 0x73, 0x203E_0001));
        def_window_proc(&ctx, &mut program, 0x12, f4.message, f4.wparam, f4.lparam);
        assert!(program.sent.is_empty(), "nothing sent to the editor: {:x?}", program.sent);
        // The program's queue: WM_SYSCOMMAND SC_CLOSE for the main window
        // (posted, so before the keys' releases), then the releases.
        let rest = take_all(&ctx, &mut program);
        assert_eq!(
            rest,
            [(0x10, WM_SYSCOMMAND, SC_CLOSE, 0), (0x12, WM_SYSKEYUP, 0x73, 0xE03E_0001), (0x12, WM_SYSKEYUP, 0x12, 0xC038_0001)]
        );
        // The main window's procedure hands SC_CLOSE on: WM_CLOSE to it.
        def_window_proc(&ctx, &mut program, 0x10, WM_SYSCOMMAND, SC_CLOSE, 0);
        assert_eq!(program.sent, [(0x10, WM_CLOSE, 0, 0)]);
        assert!(is_window(&ctx, 0x12), "the editor is still there");
    }

    #[test]
    fn alt_f4_does_not_close_a_window_whose_class_has_no_close() {
        let ctx = ApiContext::default();
        let mut program = Program::default();
        main_window_with_editor(&ctx, CS_NOCLOSE);
        def_window_proc(&ctx, &mut program, 0x12, WM_SYSKEYDOWN, 0x73, 0x203E_0001);
        assert!(take_all(&ctx, &mut program).is_empty());
        // F10 then F4 (WM_SYSKEYDOWN without Alt's bit): no close either.
        let ctx = ApiContext::default();
        main_window_with_editor(&ctx, 0);
        def_window_proc(&ctx, &mut program, 0x12, WM_SYSKEYDOWN, 0x73, 0x003E_0001);
        assert!(take_all(&ctx, &mut program).is_empty());
        assert!(program.sent.is_empty());
    }

    #[test]
    fn key_messages_carry_the_scan_code_and_ctrl_letters_their_control_character() {
        // #34: Qt looks its key map up by the scan code in lParam and asks
        // GetKeyState(VK_LCONTROL) whether Ctrl is held. Ctrl+S as the
        // keyboard gives it (WM_CHAR 0x13), and an arrow key (extended).
        let ctx = ApiContext::default();
        let mut program = Program::default();
        main_window_with_editor(&ctx, 0);
        for (vk, down, ch) in [(0x11, true, None), (0x53, true, Some(0x13)), (0x53, false, None), (0x11, false, None), (0x25, true, None)] {
            ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch, origin: None, given: None });
        }
        let mut seen = Vec::new();
        while let Some(m) = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYUP, true, false) {
            let lctrl = dispatch(&ctx, &mut program, &ImportName::ByName("GetKeyState".into()), &[0xA2], 0).unwrap().value & 0x8000 != 0;
            seen.push((m.message, m.wparam, m.lparam, lctrl));
        }
        assert_eq!(
            seen,
            [
                (WM_KEYDOWN, 0x11, 0x001D_0001, true),
                (WM_KEYDOWN, 0x53, 0x001F_0001, true),
                (WM_KEYUP, 0x53, 0xC01F_0001, true),
                (WM_KEYUP, 0x11, 0xC01D_0001, false),
                (WM_KEYDOWN, 0x25, 0x014B_0001, false),
            ]
        );
        // The S's character waits for TranslateMessage, with its lParam.
        let chars: Vec<(u32, u32, u32)> = ctx.shared.borrow().gui.pending_chars.iter().map(|m| (m.message, m.wparam, m.lparam)).collect();
        assert_eq!(chars, [(WM_CHAR, 0x13, 0x001F_0001)]);
        // MapVirtualKey agrees with the lParam.
        assert_eq!(key_lparam(0x53) >> 16 & 0xFF, crate::win32::xp_user::scan_of(0x53));
    }

    /// #134, #135: the Visual C++ redistributable's window is driven by
    /// keys alone, Alt+A, Alt+I, Alt+C. A letter typed while Alt is held
    /// is a system key: WM_SYSKEYDOWN with Alt's context bit, and its
    /// character waits for TranslateMessage as WM_SYSCHAR (what
    /// IsDialogMessage looks a mnemonic up by), not WM_CHAR.
    #[test]
    fn a_letter_typed_under_alt_is_a_system_key_and_its_character_wm_syschar() {
        let ctx = ApiContext::default();
        let mut program = Program::default();
        main_window_with_editor(&ctx, 0);
        for (vk, down, ch) in [(0x12, true, None), (0x41, true, Some('a' as u32)), (0x41, false, None), (0x12, false, None), (0x41, true, Some('a' as u32))] {
            ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch, origin: None, given: None });
        }
        let mut seen = Vec::new();
        while let Some(m) = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_SYSKEYUP, true, false) {
            if !matches!(m.message, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP) {
                continue;
            }
            seen.push((m.message, m.wparam, m.lparam));
        }
        // Alt, then the letter with Alt's context bit (29) and its scan
        // code; once Alt is up again the letter is an ordinary key.
        assert_eq!(seen.len(), 5, "{seen:x?}");
        assert_eq!(seen[..2], [(WM_SYSKEYDOWN, 0x12, 0x2038_0001), (WM_SYSKEYDOWN, 0x41, 0x201E_0001)]);
        assert_eq!((seen[2].0, seen[2].1), (WM_SYSKEYUP, 0x41));
        assert_eq!(seen[4], (WM_KEYDOWN, 0x41, 0x001E_0001));
        let chars: Vec<(u32, u32, u32)> = ctx.shared.borrow().gui.pending_chars.iter().map(|m| (m.message, m.wparam, m.lparam)).collect();
        assert_eq!(chars, [(WM_SYSCHAR, 'a' as u32, 0x201E_0001), (WM_CHAR, 'a' as u32, 0x001E_0001)]);
    }

    /// #830: the keyboard's (and SendInput's) left and right Shift, Ctrl
    /// and Alt come with their side; the key message has VK_SHIFT,
    /// VK_CONTROL or VK_MENU with the side in its lParam (the right
    /// Shift's scan code, the extended bit), and GetKeyState and
    /// GetAsyncKeyState answer for each side and for the key without one.
    #[test]
    fn a_right_shift_ctrl_or_alt_is_its_plain_key_in_the_message_and_its_own_in_the_key_states() {
        let ctx = ApiContext::default();
        let mut program = Program::default();
        main_window_with_editor(&ctx, 0);
        for (vk, down) in [(0xA1, true), (0xA3, true), (0xA3, false), (0xA1, false), (0xA5, true), (0xA5, false), (0xA0, true), (0xA0, false)] {
            ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
        }
        let state = |ctx: &ApiContext, program: &mut Program, name: &str, vk: u32| dispatch(ctx, program, &ImportName::ByName(name.into()), &[vk], 0).unwrap().value & 0x8000 != 0;
        let mut seen = Vec::new();
        while let Some(m) = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_SYSKEYUP, true, false) {
            let held: Vec<u32> = [0x10, 0xA0, 0xA1, 0x11, 0xA2, 0xA3, 0x12, 0xA4, 0xA5].into_iter().filter(|&vk| state(&ctx, &mut program, "GetKeyState", vk)).collect();
            seen.push((m.message, m.wparam, m.lparam, held));
        }
        assert_eq!(
            seen,
            [
                (WM_KEYDOWN, 0x10, 0x0036_0001, vec![0x10, 0xA1]),
                (WM_KEYDOWN, 0x11, 0x011D_0001, vec![0x10, 0xA1, 0x11, 0xA3]),
                (WM_KEYUP, 0x11, 0xC11D_0001, vec![0x10, 0xA1]),
                (WM_KEYUP, 0x10, 0xC036_0001, vec![]),
                (WM_SYSKEYDOWN, 0x12, 0x2138_0001, vec![0x12, 0xA5]),
                (WM_SYSKEYUP, 0x12, 0xC138_0001, vec![]),
                (WM_KEYDOWN, 0x10, 0x002A_0001, vec![0x10, 0xA0]),
                (WM_KEYUP, 0x10, 0xC02A_0001, vec![]),
            ]
        );
        // The keyboard now: the right Ctrl held with the left one.
        for vk in [0xA2, 0xA3] {
            ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down: true, ch: None, origin: None, given: None });
        }
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: 0xA2, down: false, ch: None, origin: None, given: None });
        while fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYUP, true, false).is_some() {}
        let held: Vec<u32> = [0x11, 0xA2, 0xA3].into_iter().filter(|&vk| state(&ctx, &mut program, "GetAsyncKeyState", vk)).collect();
        assert_eq!(held, [0x11, 0xA3]);
    }

    #[test]
    fn a_window_that_refuses_a_users_layout_switch_keeps_its_layout_and_its_keys() {
        // #692: the user switches to Polish while the program types in
        // German. The desktop types in Polish at once (it published
        // Polish) and asks; the window procedure returns 0 without
        // DefWindowProc: it refuses. Its layout stays German, the
        // desktop is told so, no WM_INPUTLANGCHANGE comes, and its keys
        // carry German's scan codes (Z: 0x15, #694).
        use crate::win32::kbdapi::{request_flags, WM_INPUTLANGCHANGE, WM_INPUTLANGCHANGEREQUEST};
        use crate::win32::kbdlayout::{GERMAN, POLISH};
        let ctx = ApiContext::default();
        let mut program = Program::default();
        main_window_with_editor(&ctx, 0);
        let flags = request_flags(POLISH.hkl(), false);
        ctx.shared.borrow().gui.shown.set_layout(POLISH.hkl());
        ctx.shared.borrow_mut().gui.push_input(RawInput::Layout { hkl: POLISH.hkl(), flags, from: GERMAN.hkl() });
        let request = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
        assert_eq!((request.hwnd, request.message, request.wparam, request.lparam), (0x12, WM_INPUTLANGCHANGEREQUEST, flags, POLISH.hkl()));
        assert_eq!(ctx.shared.borrow().gui.keyboard_layout, GERMAN.hkl(), "until it answers, the one it had");
        dispatch_message(&ctx, &mut program, request);
        assert_eq!(crate::win32::kbdapi::layout(&ctx), GERMAN.hkl());
        assert_eq!(ctx.shared.borrow().gui.shown.layout(), GERMAN.hkl(), "the desktop types in German again");
        assert!(!program.sent.iter().any(|m| m.1 == WM_INPUTLANGCHANGE));
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: 0x5A, down: true, ch: Some('z' as u32), origin: None, given: None });
        let key = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYDOWN, true, false).unwrap();
        assert_eq!(key.lparam, 0x0015_0001);
        // Taken (DefWindowProc): Polish, published, WM_INPUTLANGCHANGE to
        // the top-level window.
        ctx.shared.borrow_mut().gui.push_input(RawInput::Layout { hkl: POLISH.hkl(), flags, from: GERMAN.hkl() });
        let request = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
        crate::win32::kbdapi::def_window_proc(&ctx, &mut program, request.hwnd, request.message, request.wparam, request.lparam);
        crate::win32::kbdapi::request_answered(&ctx);
        assert_eq!(ctx.shared.borrow().gui.shown.layout(), POLISH.hkl());
        assert!(program.sent.contains(&(0x10, WM_INPUTLANGCHANGE, 238, POLISH.hkl())));
    }

    #[test]
    fn keys_typed_between_a_switch_and_its_refusal_type_in_the_programs_layout() {
        // #702: the user switches a German program to Polish
        // (Programmers) and types two keys at once; the desktop types them
        // ahead in Polish (scan 0x15: Y, 0x1A: [). The window refuses the
        // request, which comes first in its queue: both keys reach it as
        // German types them (Z and ü), with German's scan codes.
        use crate::win32::kbdapi::{request_flags, WM_INPUTLANGCHANGEREQUEST};
        use crate::win32::kbdlayout::{GERMAN, POLISH};
        use crate::win32::KeyOrigin;
        let ctx = ApiContext::default();
        let mut program = Program::default();
        main_window_with_editor(&ctx, 0);
        ctx.shared.borrow_mut().gui.keyboard_layout = GERMAN.hkl();
        let flags = request_flags(POLISH.hkl(), false);
        let ahead = |scan: u8| Some(KeyOrigin { hkl: POLISH.hkl(), scan, ..KeyOrigin::default() });
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.shown.set_layout(POLISH.hkl());
            shared.gui.push_input(RawInput::Layout { hkl: POLISH.hkl(), flags, from: GERMAN.hkl() });
            shared.gui.push_input(RawInput::Key { vk: 0x59, down: true, ch: Some('y' as u32), origin: ahead(0x15), given: None });
            shared.gui.push_input(RawInput::Key { vk: 0x59, down: false, ch: None, origin: ahead(0x15), given: None });
            shared.gui.push_input(RawInput::Key { vk: 0xDB, down: true, ch: Some('[' as u32), origin: ahead(0x1A), given: None });
        }
        let request = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
        assert_eq!(request.message, WM_INPUTLANGCHANGEREQUEST, "the request comes before the keys");
        dispatch_message(&ctx, &mut program, request);
        assert_eq!(crate::win32::kbdapi::layout(&ctx), GERMAN.hkl(), "refused");
        let first = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYDOWN, true, false).unwrap();
        assert_eq!((first.wparam, first.lparam >> 16 & 0xFF), (0x5A, 0x15), "German's Z, where German has it");
        let up = fetch_message(&ctx, &mut program, 0, WM_KEYUP, WM_KEYUP, true, false).unwrap();
        assert_eq!((up.wparam, up.lparam >> 16 & 0xFF), (0x5A, 0x15));
        let second = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYDOWN, true, false).unwrap();
        assert_eq!((second.wparam, second.lparam >> 16 & 0xFF), (0xBA, 0x1A), "German's ü (VK_OEM_1)");
        let chars: Vec<u32> = ctx.shared.borrow().gui.pending_chars.iter().map(|m| m.wparam).collect();
        assert_eq!(chars, vec!['z' as u32, 'ü' as u32]);
        // One that takes the switch types what the desktop typed.
        ctx.shared.borrow_mut().gui.pending_chars.clear();
        crate::win32::kbdapi::activate(&ctx, &mut program, POLISH.hkl(), false);
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk: 0x59, down: true, ch: Some('y' as u32), origin: ahead(0x15), given: None });
        let key = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYDOWN, true, false).unwrap();
        assert_eq!((key.wparam, key.lparam >> 16 & 0xFF), (0x59, 0x15));
        assert_eq!(ctx.shared.borrow().gui.pending_chars.back().map(|m| m.wparam), Some('y' as u32));
    }

    #[test]
    fn a_dead_key_typed_ahead_before_a_refusal_carries_its_accent() {
        // #715: a German program; the user switches to Polish (Programmers)
        // and types scan 0x0D ('=' in Polish, the dead ´ in German) and e
        // at once; the program refuses. As on Windows, where its thread
        // translates both in German: WM_DEADCHAR ´, then WM_CHAR é.
        use crate::win32::kbdapi::{request_flags, VK_PACKET, WM_INPUTLANGCHANGEREQUEST};
        use crate::win32::kbdlayout::{GERMAN, POLISH};
        use crate::win32::KeyOrigin;
        let ctx = ApiContext::default();
        let mut program = Program::default();
        main_window_with_editor(&ctx, 0);
        ctx.shared.borrow_mut().gui.keyboard_layout = GERMAN.hkl();
        let flags = request_flags(POLISH.hkl(), false);
        let ahead = |scan: u8| Some(KeyOrigin { hkl: POLISH.hkl(), scan, ..KeyOrigin::default() });
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.shown.set_layout(POLISH.hkl());
            shared.gui.push_input(RawInput::Layout { hkl: POLISH.hkl(), flags, from: GERMAN.hkl() });
            for (vk, scan, ch) in [(0xBB, 0x0D, '='), (0x45, 0x12, 'e')] {
                shared.gui.push_input(RawInput::Key { vk, down: true, ch: Some(ch as u32), origin: ahead(scan), given: None });
                shared.gui.push_input(RawInput::Key { vk, down: false, ch: None, origin: ahead(scan), given: None });
            }
        }
        let request = fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap();
        assert_eq!(request.message, WM_INPUTLANGCHANGEREQUEST);
        dispatch_message(&ctx, &mut program, request);
        assert_eq!(crate::win32::kbdapi::layout(&ctx), GERMAN.hkl(), "refused");
        let mut keys = Vec::new();
        while let Some(m) = fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYUP, true, false) {
            keys.push((m.message, m.wparam));
        }
        assert_eq!(keys, [(WM_KEYDOWN, 0xDD), (WM_KEYUP, 0xDD), (WM_KEYDOWN, 0x45), (WM_KEYUP, 0x45)], "German's keys");
        let chars: Vec<(u32, u32)> = ctx.shared.borrow().gui.pending_chars.iter().map(|m| (m.message, m.wparam)).collect();
        assert_eq!(chars, [(WM_DEADCHAR, '´' as u32), (WM_CHAR, 'é' as u32)]);
        assert_eq!(ctx.shared.borrow().gui.retyped_dead, 0, "taken");
        // ´ typed ahead, then x after the refusal (the desktop types in
        // German again, and held no accent of its own): ´ and x, both from
        // the one TranslateMessage of x's key.
        ctx.shared.borrow_mut().gui.pending_chars.clear();
        let german = Some(KeyOrigin { hkl: GERMAN.hkl(), scan: 0x2D, ..KeyOrigin::default() });
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.push_input(RawInput::Key { vk: 0xBB, down: true, ch: Some('=' as u32), origin: ahead(0x0D), given: None });
            // The accent of a dead key the desktop held in Polish: gone.
            shared.gui.push_input(RawInput::Key { vk: VK_PACKET, down: true, ch: Some('~' as u32), origin: ahead(0), given: None });
            shared.gui.push_input(RawInput::Key { vk: 0x58, down: true, ch: Some('x' as u32), origin: german, given: None });
        }
        while fetch_message(&ctx, &mut program, 0, WM_KEYDOWN, WM_KEYUP, true, false).is_some() {}
        let chars: Vec<(u32, u32)> = ctx.shared.borrow().gui.pending_chars.iter().map(|m| (m.message, m.wparam)).collect();
        assert_eq!(chars, [(WM_DEADCHAR, '´' as u32), (WM_CHAR, '´' as u32), (WM_CHAR, 'x' as u32)]);
        let mut shared = ctx.shared.borrow_mut();
        let x = shared.gui.pending_chars[1].lparam;
        shared.gui.pending_chars.pop_front();
        shared.gui.posted.clear();
        assert!(post_key_chars(&mut shared.gui, 0x12, Some(x)));
        let posted: Vec<u32> = shared.gui.posted.iter().map(|m| m.wparam).collect();
        assert_eq!(posted, ['´' as u32, 'x' as u32], "in order");
        assert!(shared.gui.pending_chars.is_empty());
    }

    #[test]
    fn get_key_state_answers_as_windows_does_for_each_side() {
        // #34: Qt tests GetKeyState(VK_LCONTROL) & 0x80. Windows gives a
        // held key as the SHORT 0xFF80 (bit 0 when toggled), so both 0x80
        // and 0x8000 are set; the right-hand keys are up when the left
        // ones (the only ones OTW's keyboard gives) are held.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        ctx.shared.borrow_mut().gui.keys[0x11] = 0x81;
        ctx.shared.borrow_mut().gui.keys[0x12] = 0x80;
        ctx.shared.borrow_mut().gui.async_keys[0x11] = 0x81;
        let mut call = |name: &str, vk: u32| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), &[vk], 0).unwrap().value;
        assert_eq!(call("GetKeyState", 0x11), 0xFFFF_FF81);
        assert_eq!(call("GetKeyState", 0xA2), 0xFFFF_FF81, "VK_LCONTROL");
        assert_eq!(call("GetKeyState", 0xA3), 0, "VK_RCONTROL");
        assert_eq!(call("GetKeyState", 0xA4), 0xFFFF_FF80, "VK_LMENU");
        assert_eq!(call("GetKeyState", 0xA5), 0, "VK_RMENU: no AltGr");
        assert_eq!(call("GetKeyState", 0x41), 0);
        assert_eq!(call("GetAsyncKeyState", 0xA2), 0xFFFF_8000);
        assert_eq!(call("GetKeyboardState", 0x2000), 1);
        let keys = memory.read_bytes(0x2000, 256).unwrap();
        assert_eq!((keys[0xA2], keys[0xA3], keys[0xA4], keys[0xA5]), (0x81, 0, 0x80, 0));
    }

    /// A Qt-like main window 0x10 that disabled itself (WS_DISABLED, as Qt
    /// blocks a window under a modal dialog) and the modal dialog 0x20 it
    /// owns, active, with the focus on its edit box 0x22.
    fn main_window_under_a_modal_dialog(ctx: &ApiContext) {
        let mut shared = ctx.shared.borrow_mut();
        let window = |hwnd: u32, class: &str| GuestWindow { hwnd, class: class.into(), wndproc: PROGRAM_PROC, visible: true, width: 300, height: 200, ..Default::default() };
        shared.gui.windows.push(GuestWindow { disabled: true, ..window(0x10, "Qt653QWindowIcon") });
        shared.gui.windows.push(GuestWindow { owner: 0x10, ..window(0x20, "#32770") });
        shared.gui.windows.push(GuestWindow { parent: 0x20, style: WS_CHILD, ..window(0x22, "Edit") });
        shared.gui.active_hwnd = 0x20;
        shared.gui.focus_hwnd = 0x22;
    }

    #[test]
    fn the_owner_of_a_common_dialog_that_closes_is_activated_and_focused_even_while_disabled() {
        // #136: NotepadNext (Qt 6) disables its window itself while the Save
        // As dialog is up and enables it only after the dialog is gone. The
        // common dialog activates its owner as it closes (Wine's EndDialog:
        // SetForegroundWindow(owner)); activation gives the focus to the
        // window activated even though it is disabled, so Qt sees
        // WM_SETFOCUS, makes it its focus window again, and runs its Ctrl
        // shortcuts for it.
        let ctx = ApiContext::default();
        let mut program = Program::default();
        main_window_under_a_modal_dialog(&ctx);
        // What the file dialog does as it ends (controls.rs).
        destroy_window(&ctx, &mut program, 0x20);
        // The owner is disabled: destroying the dialog activates nothing.
        assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0);
        program.sent.clear();
        activate(&ctx, &mut program, 0x10, 1);
        // (Its WM_WINDOWPOSCHANGING first, #882.)
        assert_eq!(program.sent.remove(0).1, WM_WINDOWPOSCHANGING);
        assert_eq!(
            program.sent,
            [(0x10, WM_ACTIVATEAPP, 1, 0), (0x10, WM_NCACTIVATE, 1, 0), (0x10, WM_ACTIVATE, 1, 0), (0x10, WM_SETFOCUS, 0, 0)]
        );
        let shared = ctx.shared.borrow();
        assert_eq!((shared.gui.active_hwnd, shared.gui.focus_hwnd), (0x10, 0x10));
        drop(shared);
        // SetFocus itself still refuses a disabled window.
        assert_eq!(set_focus(&ctx, &mut program, 0x10), 0x10);
        ctx.shared.borrow_mut().gui.focus_hwnd = 0;
        assert_eq!(set_focus(&ctx, &mut program, 0x10), 0);
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, 0);
    }

    #[test]
    fn an_active_owned_window_that_goes_passes_the_activation_to_its_owner_if_it_can_take_it() {
        // Wine's WINPOS_ActivateOtherWindow: the owner if it is on show and
        // enabled, else the topmost window that can be activated.
        for destroy in [false, true] {
            let ctx = ApiContext::default();
            let mut program = Program::default();
            main_window_under_a_modal_dialog(&ctx);
            // Another window, above the owner in the z-order.
            ctx.shared.borrow_mut().gui.windows.insert(1, GuestWindow { hwnd: 0x30, wndproc: PROGRAM_PROC, visible: true, ..Default::default() });
            // Enabled again first (as a modal dialog's owner is): the owner.
            ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().disabled = false;
            if destroy {
                destroy_window(&ctx, &mut program, 0x20);
            } else {
                show_window(&ctx, &mut program, 0x20, 0);
            }
            let shared = ctx.shared.borrow();
            assert_eq!((shared.gui.active_hwnd, shared.gui.focus_hwnd), (0x10, 0x10), "destroyed: {destroy}");
            drop(shared);
            assert!(program.sent.iter().any(|&(hwnd, message, _, _)| (hwnd, message) == (0x10, WM_SETFOCUS)));
            // Still disabled: not the owner, but the next window that can be.
            let ctx = ApiContext::default();
            main_window_under_a_modal_dialog(&ctx);
            ctx.shared.borrow_mut().gui.windows.insert(0, GuestWindow { hwnd: 0x30, wndproc: PROGRAM_PROC, visible: true, ..Default::default() });
            if destroy {
                destroy_window(&ctx, &mut program, 0x20);
            } else {
                show_window(&ctx, &mut program, 0x20, 0);
            }
            assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0x30, "destroyed: {destroy}");
        }
    }

    #[test]
    fn a_window_of_size_zero_is_not_one_the_user_sees() {
        // #135: WiX Burn's message window, CreateWindowExW(WS_EX_TOOLWINDOW,
        // "WixBurnMessageWindow", NULL, WS_POPUP | WS_VISIBLE,
        // CW_USEDEFAULT, 8, 0, 0, ...): on show, but nothing to see; it may
        // not take the foreground (nor the keyboard on the desktop).
        let burn = GuestWindow { hwnd: 0x10, style: 0x8000_0000, ex_style: 0x80, visible: true, ..Default::default() };
        assert!(!shown_to_the_user(&burn));
        assert!(shown_to_the_user(&GuestWindow { width: 485, height: 300, ..burn.clone() }));
        assert!(!shown_to_the_user(&GuestWindow { width: 485, height: 300, visible: false, ..burn }));
    }

    #[test]
    fn set_window_long_gives_back_the_style_get_window_long_gave() {
        // Qt reads the style, sets or clears WS_DISABLED and writes it back;
        // the value SetWindowLong returns has WS_VISIBLE and WS_DISABLED as
        // GetWindowLong has them. (A top-level window keeps
        // WS_CLIPSIBLINGS, which CreateWindowEx gave it: #953.)
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, style: 0x04CF_0000, visible: true, ..Default::default() });
        let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
        assert_eq!(call("GetWindowLongA", &[0x10, (-16i32) as u32]), 0x14CF_0000);
        assert_eq!(call("SetWindowLongA", &[0x10, (-16i32) as u32, 0x18CF_0000]), 0x14CF_0000);
        assert_eq!(call("SetWindowLongA", &[0x10, (-16i32) as u32, 0x10CF_0000]), 0x1CCF_0000);
        assert_eq!(call("IsWindowEnabled", &[0x10]), 1);
    }

    /// A program whose window procedure notes WM_STYLECHANGING and
    /// WM_STYLECHANGED (wParam, styleOld, styleNew) and, told of a
    /// GWL_STYLE change, adds `added` to styleNew.
    struct StyleProgram {
        memory: crate::win32::nt6::testing::Sparse,
        seen: Vec<(u32, i32, u32, u32)>,
        added: u32,
    }

    impl GuestMemory for StyleProgram {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            assert_eq!(func, PROGRAM_PROC);
            let (msg, wparam, lparam) = (args[1], args[2], args[3]);
            if msg == WM_STYLECHANGING || msg == WM_STYLECHANGED {
                let (old, new) = (self.memory.read_u32(lparam).unwrap(), self.memory.read_u32(lparam + 4).unwrap());
                self.seen.push((msg, wparam as i32, old, new));
                if msg == WM_STYLECHANGING && wparam as i32 == -16 {
                    let _ = self.memory.write_u32(lparam + 4, new | self.added);
                }
            }
            Some(0)
        }
    }

    /// #634: SetWindowLong(GWL_STYLE) sends WM_STYLECHANGING with a
    /// STYLESTRUCT (the style as GetWindowLong gives it, and the one
    /// asked for), takes the styleNew the window leaves, and sends
    /// WM_STYLECHANGED with the old and the one taken; GWL_EXSTYLE the
    /// same, WS_EX_TOPMOST not changed by it (Wine's set_window_long); a
    /// minimized window stays so. Both layouts (SetWindowLongPtr is
    /// served by SetWindowLong for these).
    #[test]
    fn set_window_long_of_a_style_sends_style_changing_and_changed() {
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = ptr_size == 8;
            let mut program = StyleProgram { memory: crate::win32::nt6::testing::Sparse::new(ptr_size), seen: Vec::new(), added: 0x4 };
            ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, style: 0x04CF_0000, visible: true, wndproc: PROGRAM_PROC, ..Default::default() });
            let call = |program: &mut StyleProgram, name: &str, args: &[u32]| dispatch(&ctx, program, &ImportName::ByName(name.into()), args, 0).unwrap().value;
            assert_eq!(call(&mut program, "SetWindowLongA", &[0x10, (-16i32) as u32, 0x18CF_0000]), 0x14CF_0000, "{ptr_size}");
            // (WS_CLIPSIBLINGS kept on a top-level window, #953.)
            assert_eq!(program.seen, vec![(WM_STYLECHANGING, -16, 0x14CF_0000, 0x18CF_0000), (WM_STYLECHANGED, -16, 0x14CF_0000, 0x1CCF_0004)], "{ptr_size}");
            assert_eq!(call(&mut program, "GetWindowLongA", &[0x10, (-16i32) as u32]), 0x1CCF_0004, "{ptr_size}: what the window left");
            assert_eq!(call(&mut program, "IsWindowEnabled", &[0x10]), 0);
            program.seen.clear();
            ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().ex_style = 0x8;
            assert_eq!(call(&mut program, "SetWindowLongA", &[0x10, (-20i32) as u32, 0x200]), 0x8, "{ptr_size}");
            // (WS_EX_WINDOWEDGE for its WS_THICKFRAME, #953.)
            assert_eq!(program.seen, vec![(WM_STYLECHANGING, -20, 0x8, 0x200), (WM_STYLECHANGED, -20, 0x8, 0x308)], "{ptr_size}: WS_EX_TOPMOST stays");
            assert_eq!(call(&mut program, "GetWindowLongA", &[0x10, (-20i32) as u32]), 0x308);
            // Minimized: WS_MINIMIZE kept.
            ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().minimized = true;
            program.added = 0;
            call(&mut program, "SetWindowLongA", &[0x10, (-16i32) as u32, 0x10CF_0000]);
            assert_eq!(call(&mut program, "GetWindowLongA", &[0x10, (-16i32) as u32]), 0x34CF_0000, "{ptr_size}");
            // No such window: 0, nothing sent.
            program.seen.clear();
            assert_eq!(call(&mut program, "SetWindowLongA", &[0x99, (-16i32) as u32, 0]), 0);
            assert!(program.seen.is_empty());
        }
    }

    // ── SetWindowRgn (#259) ──

    #[test]
    fn a_window_region_shapes_hit_testing_drawing_and_what_shows() {
        use crate::kernel::pe::ImportName;
        const TOP: u32 = 0x200;
        const CHILD: u32 = 0x300;
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(GuestWindow { hwnd: TOP, x: 100, y: 50, width: 40, height: 30, style: WS_POPUP, visible: true, ..Default::default() });
            shared.gui.windows.push(GuestWindow { hwnd: CHILD, parent: TOP, width: 40, height: 30, style: WS_CHILD, visible: true, ..Default::default() });
        }
        let mut memory = Sparse(Default::default(), 1);
        let user = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
        let gdi = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value;
        let words = |memory: &mut Sparse, at: u32| -> Vec<i32> { memory.read_bytes(at, 16).unwrap().chunks_exact(4).map(|b| i32::from_le_bytes(b.try_into().unwrap())).collect() };

        // No region yet: ERROR.
        let none = gdi(&mut memory, "CreateRectRgn", &[0, 0, 0, 0]);
        assert_eq!(user(&mut memory, "GetWindowRgn", &[TOP, none]), 0);
        assert_eq!(user(&mut memory, "GetWindowRgnBox", &[TOP, 0x100]), 0);
        let ellipse = gdi(&mut memory, "CreateEllipticRgn", &[0, 0, 40, 30]);
        assert_eq!(user(&mut memory, "SetWindowRgn", &[TOP, ellipse, 1]), 1);
        // The system owns the region now: it is gone from the program's
        // handles. bRedraw: the window is painted again.
        assert_eq!(gdi(&mut memory, "DeleteObject", &[ellipse]), 0, "already the system's");
        assert!(ctx.shared.borrow().gui.window(TOP).is_some_and(|w| w.nc_dirty));
        // Window coordinates: its box is the ellipse's, not moved to (100, 50).
        assert_eq!(user(&mut memory, "GetWindowRgnBox", &[TOP, 0x100]), 3, "COMPLEXREGION");
        assert_eq!(words(&mut memory, 0x100), [0, 0, 39, 29]);
        // GetWindowRgn copies it into the program's region.
        let copy = gdi(&mut memory, "CreateRectRgn", &[0, 0, 0, 0]);
        assert_eq!(user(&mut memory, "GetWindowRgn", &[TOP, copy]), 3);
        assert_eq!(gdi(&mut memory, "PtInRegion", &[copy, 0, 0]), 0);
        assert_eq!(gdi(&mut memory, "PtInRegion", &[copy, 20, 15]), 1);
        gdi(&mut memory, "OffsetRgn", &[copy, 5, 5]);
        user(&mut memory, "GetWindowRgnBox", &[TOP, 0x100]);
        assert_eq!(words(&mut memory, 0x100), [0, 0, 39, 29], "a copy");

        // The mouse: a corner outside the ellipse is the desktop's.
        {
            let shared = ctx.shared.borrow();
            assert_eq!(top_level_at(&shared.gui, 100, 50), None);
            assert_eq!(top_level_at(&shared.gui, 120, 65), Some(TOP));
        }
        assert_eq!(user(&mut memory, "WindowFromPoint", &[100, 50]), DESKTOP_HWND);
        // Drawing: the window's DCs are clipped to it.
        {
            let shared = ctx.shared.borrow();
            let (_, _, _, clip) = dc_geometry(&shared.gui, TOP, false).unwrap();
            assert!(!clip.contains(0, 0) && clip.contains(20, 15) && !clip.contains(39, 15));
            // What shows on the screen: the ellipse, at the window's place.
            let rects = shown_rects(shared.gui.window(TOP).unwrap(), 40, 30);
            let shows = |x: i32, y: i32| rects.iter().any(|r| r.contains(x, y));
            assert!(!shows(100, 50) && shows(120, 65) && !shows(139, 65) && shows(100, 65));
        }

        // A child's region, in the child's coordinates: outside it the
        // mouse goes to the parent, and the child's drawing stops there.
        let square = gdi(&mut memory, "CreateRectRgn", &[0, 0, 12, 12]);
        assert_eq!(user(&mut memory, "SetWindowRgn", &[CHILD, square, 0]), 1);
        {
            let shared = ctx.shared.borrow();
            assert_eq!(child_at(&shared.gui, TOP, 110, 60), CHILD);
            assert_eq!(child_at(&shared.gui, TOP, 125, 65), TOP);
            let (_, _, _, clip) = dc_geometry(&shared.gui, CHILD, true).unwrap();
            assert!(clip.contains(10, 10) && !clip.contains(12, 10) && !clip.contains(1, 1), "the child's square within the parent's ellipse");
        }

        // A null region: the whole rectangle again.
        assert_eq!(user(&mut memory, "SetWindowRgn", &[TOP, 0, 1]), 1);
        assert_eq!(user(&mut memory, "GetWindowRgnBox", &[TOP, 0x100]), 0);
        assert_eq!(top_level_at(&ctx.shared.borrow().gui, 100, 50), Some(TOP));
        assert_eq!(shown_rects(ctx.shared.borrow().gui.window(TOP).unwrap(), 40, 30), [Rect::new(100, 50, 140, 80)]);
        // Not a window, or not a region: FALSE, and the region stays the
        // program's.
        let other = gdi(&mut memory, "CreateRectRgn", &[0, 0, 5, 5]);
        assert_eq!(user(&mut memory, "SetWindowRgn", &[0x999, other, 1]), 0);
        assert_eq!(user(&mut memory, "SetWindowRgn", &[TOP, copy + 0x1000, 1]), 0);
        assert_eq!(gdi(&mut memory, "DeleteObject", &[other]), 1);
    }

    /// #408: NotepadNext's Save As dialog came more than the script's
    /// fixed 4 s after Ctrl+S on a busy host; the file name went into the
    /// document, the script ran out with NotepadNext still open, and the
    /// run never ended. The step `f` waits for the window itself: by
    /// class, or by how its title starts.
    #[test]
    fn the_foreground_step_waits_for_the_window_it_names() {
        // Not there yet: it stays, with a tenth of a second less.
        assert_eq!(foreground_step("f #32770", Some(("Qt653QWindowIcon", "New 1 - Notepad Next"))), Look::Again("f #32770 29.9".into()));
        assert_eq!(foreground_step("f #32770 5", None), Look::Again("f #32770 4.9".into()));
        // There: the script goes on. Classes as Windows compares them,
        // titles by how they start: NotepadNext's title once saved, not
        // its title with changes ("*" first), nor its "Save File - Notepad
        // Next" box.
        assert_eq!(foreground_step("f #32770 4.9", Some(("#32770", "Save As"))), Look::Done);
        assert_eq!(foreground_step("f qt653qwindowicon", Some(("Qt653QWindowIcon", ""))), Look::Done);
        let saved = "C:\\Users\\admin\\Documents\\keys.txt - Notepad Next";
        assert_eq!(foreground_step("f C:\\Users", Some(("Qt653QWindowIcon", saved))), Look::Done);
        assert_eq!(foreground_step("f C:\\Users", Some(("Qt653QWindowIcon", &format!("*{saved}")))), Look::Again("f C:\\Users 29.9".into()));
        assert_eq!(foreground_step("f *C:\\Users", Some(("Qt653QWindowIcon", &format!("*{saved}")))), Look::Done);
        assert_eq!(foreground_step("f Save", Some(("Qt653QWindowIcon", "Save File - Notepad Next"))), Look::Done);
        assert_eq!(foreground_step("f Notepad", Some(("Qt653QWindowIcon", "Save File - Notepad Next"))), Look::Again("f Notepad 29.9".into()));
        assert_eq!(foreground_step("f save", Some(("#32770", "Save As"))), Look::Again("f save 29.9".into()), "titles match case and all");
        // Out of time: the script goes on as written (the run fails, it
        // does not hang on the step).
        assert_eq!(foreground_step("f #32770 0.0", Some(("Qt653QWindowIcon", ""))), Look::OutOfTime);
        assert_eq!(foreground_step("f #32770 0.05", None), Look::Again("f #32770 0.0".into()));
        // A step that names nothing matches nothing.
        assert_eq!(foreground_step("f", Some(("", ""))), Look::Again("f  29.9".into()));
    }

    /// The step, fed from a program's script: while the window is not in
    /// the foreground nothing after it is fed, and it looks again in a
    /// tenth of a second, as a timed wait (`t`) that every way of waiting
    /// for messages already honours.
    /// A process of its own for a test that feeds a script. The script
    /// goes through the kernel objects every test shares: one fed as
    /// process 1 (`ApiContext::default`'s) took up what another test's
    /// child had left there for its parent, process 1 too (#490).
    fn own_process() -> ApiContext {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx
    }

    #[test]
    fn a_foreground_step_holds_back_the_keys_after_it() {
        let ctx = own_process();
        ctx.shared.borrow_mut().gui.script = Some(["f NoSuchWindowClass408 5", "k 13"].map(String::from).into());
        let before = std::time::Instant::now();
        assert!(feed_script(&ctx));
        let shared = ctx.shared.borrow();
        assert_eq!(shared.gui.script, Some(["f NoSuchWindowClass408 4.9", "k 13"].map(String::from).into()));
        assert!(shared.gui.input.is_empty(), "no key fed");
        let until = shared.gui.script_until.expect("a timed wait");
        assert!(until >= before + std::time::Duration::from_millis(FOREGROUND_POLL_MS) && until <= std::time::Instant::now() + std::time::Duration::from_millis(FOREGROUND_POLL_MS));
    }

    /// #644: a script clicks a dialog's controls by their id (`m #id x
    /// y`), wherever the dialog's font put them: IrfanView's Print
    /// Preview (style and frame as it makes it, at 0, 0, its client 3, 21
    /// in) has its left margin's up-down (0x406) at 96, 330 in it, which
    /// clicks tuned to another font's layout missed. A control of another
    /// top-level window with the same id is not it; a hidden one comes
    /// after a visible one; no such control, no point.
    #[test]
    fn a_scripted_move_finds_a_control_by_its_id() {
        let mut gui = GuiState::default();
        let dialog = GuestWindow { hwnd: 0x1012, class: "#32770".into(), style: 0x80c8_0ac0, ex_style: 1, width: 645, height: 567, visible: true, ..Default::default() };
        let child = |hwnd: u32, parent: u32, id: u32, x: i32, y: i32, visible: bool| GuestWindow {
            hwnd,
            parent,
            id,
            x,
            y,
            width: 16,
            height: 20,
            style: WS_CHILD,
            visible,
            class: "msctls_updown32".into(),
            ..Default::default()
        };
        let other = GuestWindow { hwnd: 0x2000, class: "Other".into(), x: 300, y: 200, width: 200, height: 100, visible: true, ..Default::default() };
        gui.windows.extend([dialog, other, child(0x2002, 0x2000, 0x406, 5, 5, true), child(0x103a, 0x1012, 0x406, 96, 330, true), child(0x103e, 0x1012, 0x407, 96, 354, true)]);
        assert_eq!(client_screen_origin(&gui, 0x1012), (8, 8 + CAPTION_HEIGHT));
        assert_eq!(control_point(&gui, 0x1012, 0x406, 8, 4), Some((112, 342 + CAPTION_HEIGHT)));
        assert_eq!(control_point(&gui, 0x1012, 0x407, 8, 4), Some((112, 366 + CAPTION_HEIGHT)));
        assert_eq!(control_point(&gui, 0x2000, 0x406, 0, 0), Some((305, 205)), "the other window's");
        assert_eq!(control_point(&gui, 0x1012, 0x405, 8, 4), None);
        assert_eq!(control_point(&gui, 0x1000, 0x406, 8, 4), None, "not a window there is");
        // Moved (a dialog laid out in a wider font): the point moves too.
        gui.window_mut(0x103a).unwrap().x = 112;
        assert_eq!(control_point(&gui, 0x1012, 0x406, 8, 4), Some((128, 342 + CAPTION_HEIGHT)));
        // A hidden control with the id comes after the visible one.
        gui.windows.insert(2, child(0x1050, 0x1012, 0x407, 400, 400, false));
        assert_eq!(control_point(&gui, 0x1012, 0x407, 8, 4), Some((112, 366 + CAPTION_HEIGHT)));
        gui.window_mut(0x103e).unwrap().visible = false;
        assert!(control_point(&gui, 0x1012, 0x407, 8, 4).is_some(), "a hidden one when only hidden ones are");
    }

    /// The step fed from a script: a control there is not moves nothing,
    /// and the script goes on.
    #[test]
    fn a_scripted_move_to_no_control_moves_nothing() {
        let ctx = own_process();
        ctx.shared.borrow_mut().gui.script = Some(["m #0x7fff 8 4", "k 13"].map(String::from).into());
        assert!(feed_script(&ctx));
        let shared = ctx.shared.borrow();
        assert!(shared.gui.input.is_empty(), "no move fed");
        assert_eq!(shared.gui.script, Some(["k 13"].map(String::from).into()));
    }

    /// #492: a button step is where the script's pointer is: the last
    /// pointer event still queued, past keys, else the cursor.
    #[test]
    fn the_script_pointer_is_its_last_queued_pointer_event() {
        let mut gui = GuiState::default();
        gui.cursor = (5, 6);
        assert_eq!(script_pointer(&gui), (5, 6), "nothing queued: the cursor");
        gui.input.push_back(RawInput::Move { x: 630, y: 70 });
        gui.input.push_back(RawInput::Key { vk: 27, down: true, ch: None, origin: None, given: None });
        assert_eq!(script_pointer(&gui), (630, 70), "a key after the move does not move it");
        gui.input.push_back(RawInput::Button { x: 7, y: 8, button: 0, down: true });
        assert_eq!(script_pointer(&gui), (7, 8));
        gui.input.push_back(RawInput::Wheel { x: 9, y: 10, delta: 120, horizontal: false });
        assert_eq!(script_pointer(&gui), (9, 10));
    }

    /// #492: the script runs ahead of the program. ILSpy's File menu
    /// opened on the click's down at 30, 41 while its up was still
    /// queued; the script went on to the toolbar's magnifier (`m 630 70;
    /// d; u`). The program took the old up meanwhile, which put the
    /// cursor back at 30, 41, and the click read from the cursor went
    /// there: the File menu again, never the search pane. The click goes
    /// where the script moved.
    #[test]
    fn a_scripted_click_goes_where_the_script_moved_while_the_program_lags() {
        let ctx = own_process();
        ctx.shared.borrow_mut().gui.script = Some(["m 30 41", "d", "u", "m 630 70", "d", "u"].map(String::from).into());
        for _ in 0..4 {
            assert!(feed_script(&ctx));
        }
        {
            let mut shared = ctx.shared.borrow_mut();
            // The program takes the first move and the down, then, after
            // the script moved on, the up: the cursor where that up was.
            shared.gui.input.pop_front();
            shared.gui.input.pop_front();
            assert_eq!(shared.gui.input.pop_front(), Some(RawInput::Button { x: 30, y: 41, button: 0, down: false }));
            shared.gui.cursor = (30, 41);
        }
        assert!(feed_script(&ctx));
        assert!(feed_script(&ctx));
        let shared = ctx.shared.borrow();
        let queued: Vec<RawInput> = shared.gui.input.iter().copied().collect();
        assert_eq!(
            queued,
            [RawInput::Move { x: 630, y: 70 }, RawInput::Button { x: 630, y: 70, button: 0, down: true }, RawInput::Button { x: 630, y: 70, button: 0, down: false }]
        );
    }

    /// #476: the screen steps' syntax: a rectangle, what is counted in it
    /// and how many, and the seconds (60 if not given).
    #[test]
    fn screen_steps_parse() {
        let rect = [60, 150, 210, 13];
        assert_eq!(parse_screen_wait("c 60 150 210 13 1500"), Some(ScreenWait { rect, test: ScreenTest::Changed, min: 1500, seconds: 60.0 }));
        assert_eq!(parse_screen_wait("c 60 150 210 13 1500 300"), Some(ScreenWait { rect, test: ScreenTest::Changed, min: 1500, seconds: 300.0 }));
        assert_eq!(parse_screen_wait("p 60 150 210 13 3399FF 1000 2.5"), Some(ScreenWait { rect, test: ScreenTest::Colour(0x3399FF), min: 1000, seconds: 2.5 }));
        assert_eq!(parse_screen_wait("p 60 150 210 13 #007acc 400"), Some(ScreenWait { rect, test: ScreenTest::Colour(0x007ACC), min: 400, seconds: 60.0 }));
        assert_eq!(parse_screen_wait("p 60 150 210 13 <300 800"), Some(ScreenWait { rect, test: ScreenTest::Darker(300), min: 800, seconds: 60.0 }));
        assert_eq!(parse_screen_wait("p -5 0 10 10 0 1").map(|w| w.rect), Some([-5, 0, 10, 10]));
        for bad in ["c", "c 1 2 3", "c 1 2 3 4", "c 1 2 3 x 5", "c 1 2 3 4 5 6 7", "p 1 2 3 4 3399FF", "p 1 2 3 4 blue 5", "p 1 2 3 4 <x 5", "t 5", "w 1 2 3 4 5"] {
            assert_eq!(parse_screen_wait(bad), None, "{bad}");
        }
    }

    /// A 4 by 3 screen of `colour` with pixels `(x, y, colour)` set.
    fn screen_with(colour: u32, set: &[(i32, i32, u32)]) -> Surface {
        let mut screen = Surface::new(4, 3, 24);
        screen.pixels.fill(colour);
        for &(x, y, c) in set {
            screen.pixels[(y * 4 + x) as usize] = c;
        }
        screen
    }

    /// What the steps count: changed pixels against the mark, pixels of a
    /// colour (the alpha byte ignored), darker ones; only inside both the
    /// rectangle and the screen, and with no mark (or a smaller one)
    /// everything counts as changed.
    #[test]
    fn screen_steps_count_the_pixels_of_their_rectangle() {
        let mark = screen_with(0xFFFFFF, &[]);
        let screen = screen_with(0xFFFFFF, &[(0, 0, 0x3399FF), (1, 1, 0xFF3399FF), (2, 1, 0x101010), (3, 2, 0x3399FF)]);
        let wait = |command: &str| parse_screen_wait(command).unwrap();
        assert_eq!(screen_count(&wait("c 0 0 4 3 1"), &screen, Some(&mark)), 4);
        assert_eq!(screen_count(&wait("c 0 0 2 2 1"), &screen, Some(&mark)), 2, "inside the rectangle only");
        assert_eq!(screen_count(&wait("c -10 -10 100 100 1"), &screen, Some(&mark)), 4, "inside the screen only");
        assert_eq!(screen_count(&wait("c 0 0 4 3 1"), &screen, None), 12, "no mark: all of it");
        let mut small = Surface::new(2, 2, 24);
        small.pixels.fill(0xFFFFFF);
        assert_eq!(screen_count(&wait("c 0 0 4 3 1"), &screen, Some(&small)), 2 + 8, "past the mark: changed");
        assert_eq!(screen_count(&wait("p 0 0 4 3 3399FF 1"), &screen, None), 3);
        assert_eq!(screen_count(&wait("p 0 0 4 3 <300 1"), &screen, None), 1, "the dark one");
        assert_eq!(screen_count(&wait("p 0 0 4 3 <600 1"), &screen, None), 4, "the blue ones too");
        assert_eq!(screen_count(&wait("p 4 3 10 10 3399FF 1"), &screen, None), 0, "off the screen");
    }

    /// One look: done when enough pixels pass; else the step again with
    /// a look's time less; out of time, the script goes on.
    #[test]
    fn a_screen_step_waits_until_enough_pixels_pass() {
        let mark = screen_with(0xFFFFFF, &[]);
        let drawn = screen_with(0xFFFFFF, &[(0, 0, 0), (1, 0, 0)]);
        assert_eq!(screen_step("c 0 0 4 3 2 5", &drawn, Some(&mark)), Look::Done);
        assert_eq!(screen_step("c 0 0 4 3 3 5", &drawn, Some(&mark)), Look::Again("c 0 0 4 3 3 4.75".into()));
        assert_eq!(screen_step("c 0 0 4 3 3", &mark, Some(&mark)), Look::Again("c 0 0 4 3 3 59.75".into()));
        assert_eq!(screen_step("p 0 0 4 3 000000 3 0.1", &drawn, None), Look::Again("p 0 0 4 3 000000 3 0.00".into()));
        assert_eq!(screen_step("p 0 0 4 3 000000 3 0.00", &drawn, None), Look::OutOfTime, "out of time");
        assert_eq!(screen_step("p 0 0 4 3 <10 2 1", &drawn, None), Look::Done);
        assert_eq!(screen_step("c 0 0", &drawn, None), Look::Done, "not a step: skipped");
    }

    /// The steps fed from a program's script: while the screen does not
    /// pass, nothing after them is fed and they look again as a timed wait
    /// (`t`) that every way of waiting for messages honours; `s` marks the
    /// screen a `c` step compares with. A program with no windows shows
    /// the teal desktop.
    #[test]
    fn screen_steps_hold_back_the_input_after_them() {
        let ctx = own_process();
        ctx.shared.borrow_mut().gui.screen = (4, 3);
        ctx.shared.borrow_mut().gui.script = Some(["p 0 0 4 3 FF0000 1 5", "k 13"].map(String::from).into());
        let before = std::time::Instant::now();
        assert!(feed_script(&ctx));
        {
            let shared = ctx.shared.borrow();
            assert_eq!(shared.gui.script, Some(["p 0 0 4 3 FF0000 1 4.75", "k 13"].map(String::from).into()));
            assert!(shared.gui.input.is_empty(), "no key fed");
            let until = shared.gui.script_until.expect("a timed wait");
            assert!(until >= before + std::time::Duration::from_millis(SCREEN_POLL_MS));
        }
        // The desktop's colour passes at once; the key comes next.
        let ctx = own_process();
        ctx.shared.borrow_mut().gui.screen = (4, 3);
        ctx.shared.borrow_mut().gui.script = Some(["s", "c 0 0 4 3 1 5", "p 0 0 4 3 008080 12 5", "k 13"].map(String::from).into());
        assert!(feed_script(&ctx));
        assert_eq!(ctx.shared.borrow().gui.script_mark.as_ref().map(|m| (m.width, m.height)), Some((4, 3)), "s without a path: the mark");
        assert!(feed_script(&ctx));
        assert_eq!(ctx.shared.borrow().gui.script.as_ref().and_then(|s| s.front().cloned()).as_deref(), Some("c 0 0 4 3 1 4.75"), "nothing changed since the mark");
        // The screen changes (a mark of another colour stands for it).
        ctx.shared.borrow_mut().gui.script_mark = Some(screen_with(0xFFFFFF, &[]));
        ctx.shared.borrow_mut().gui.script_until = None;
        assert!(feed_script(&ctx));
        assert!(feed_script(&ctx));
        assert!(feed_script(&ctx));
        let shared = ctx.shared.borrow();
        assert!(shared.gui.script.as_ref().is_some_and(|s| s.is_empty()), "{:?}", shared.gui.script);
        assert_eq!(shared.gui.input.len(), 2, "the key, down and up");
    }

    /// #745: a step out of time lets the script go on as written, each
    /// later step waiting out its own deadline (ILSpy's test held a job
    /// slot for its whole hour); with `OTW_INPUT_FAIL_FAST` the script
    /// ends there: only its screenshots (taken at once, for the test's
    /// checks to fail on, in order) and its `q` are left.
    #[test]
    fn a_step_out_of_time_ends_the_script_when_asked() {
        let written = || -> std::collections::VecDeque<String> {
            ["m 100 207", "d", "u", "p 25 95 55 15 007ACC 400 300", "s /tmp/active.ppm", "k 40", "f Save 30", "c 0 0 4 3 10 300", "s", "s /tmp/last.ppm", "q", "t 5"].map(String::from).into()
        };
        let mut script = written();
        assert_eq!(drop_after_out_of_time(&mut script), 8);
        assert_eq!(script, std::collections::VecDeque::from(["s /tmp/active.ppm", "s", "s /tmp/last.ppm", "q"].map(String::from)));
        // Through the step's own handling: off, nothing changes.
        let mut gui = GuiState::default();
        gui.script = Some(written());
        out_of_time(&mut gui, "p 0 0 4 3 FF0000 1 0.00", false, None);
        assert_eq!(gui.script, Some(written()), "the script goes on as written");
        out_of_time(&mut gui, "p 0 0 4 3 FF0000 1 0.00", true, None);
        assert_eq!(gui.script, Some(["s /tmp/active.ppm", "s", "s /tmp/last.ppm", "q"].map(String::from).into()));
        // A script with nothing to keep ends.
        let mut gui = GuiState::default();
        gui.script = Some(["k 13", "t 600"].map(String::from).into());
        out_of_time(&mut gui, "f Save 0.0", true, None);
        assert_eq!(gui.script, Some(std::collections::VecDeque::new()));
    }

    /// #758: a test whose program ends only through the script's last keys
    /// (WPF's window closed with Escape) names a file
    /// (`OTW_INPUT_FAIL_FILE`): the step that ended the script is written
    /// there, so the test fails at once with it rather than waiting out
    /// its own deadline for the program's end. A step out of time without
    /// fail-fast, or a script that went well, writes nothing.
    #[test]
    fn the_step_that_ended_a_script_is_written_to_the_fail_file() {
        let folder = std::env::temp_dir().join(format!("otw-failfile-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("failed.txt");
        let path = file.to_str().unwrap();
        let mut gui = GuiState::default();
        gui.script = Some(["k 32", "c 220 214 16 16 30 300", "s /tmp/x.ppm", "k 27", "t 30"].map(String::from).into());
        out_of_time(&mut gui, "p 40 40 400 260 FF0000 4800 0.00", false, Some(path));
        assert!(!file.exists(), "the script goes on: nothing to tell");
        out_of_time(&mut gui, "p 40 40 400 260 FF0000 4800 0.00", true, Some(path));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "p 40 40 400 260 FF0000 4800 0.00\n");
        assert_eq!(gui.script, Some(["s /tmp/x.ppm"].map(String::from).into()), "Escape and the wait dropped");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Fed from a program's script without the option (the default), a
    /// screen step out of time goes on with the next step.
    #[test]
    fn a_screen_step_out_of_time_goes_on_by_default() {
        let ctx = own_process();
        ctx.shared.borrow_mut().gui.screen = (4, 3);
        ctx.shared.borrow_mut().gui.script = Some(["p 0 0 4 3 FF0000 1 0", "k 13", "s"].map(String::from).into());
        assert!(feed_script(&ctx));
        assert_eq!(ctx.shared.borrow().gui.script, Some(["k 13", "s"].map(String::from).into()));
    }

    /// #415: the thread feeding the script loops in `feed_script` for the
    /// whole of a timed step (`t n`), and it did so holding the process's
    /// lock. A thread on a CPU of its own (OTW_PARALLEL_THREADS=1) could
    /// make no call meanwhile: Notepad++'s NSIS installing thread made one
    /// call per step of the script, five seconds each, and setup ran out
    /// of script before it had installed. Now another thread takes the
    /// lock while the step lasts.
    #[test]
    fn a_timed_script_step_waits_without_the_process_lock() {
        let ctx = own_process();
        ctx.shared.borrow_mut().gui.script = Some(["k 13"].map(String::from).into());
        ctx.shared.borrow_mut().gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(30));
        let (lock, hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "GetMessageW");
        let took = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let other = {
            let took = took.clone();
            std::thread::spawn(move || {
                // The installing thread's next call.
                lock.acquire();
                took.store(true, std::sync::atomic::Ordering::SeqCst);
                lock.release();
            })
        };
        let started = std::time::Instant::now();
        while !took.load(std::sync::atomic::Ordering::SeqCst) && started.elapsed() < std::time::Duration::from_secs(10) {
            assert!(feed_script(&ctx), "the step is still under way");
        }
        assert!(took.load(std::sync::atomic::Ordering::SeqCst), "the other thread never got the lock during the timed step");
        assert!(crate::kernel::lock::holding(), "the feeding thread has the lock back");
        assert!(ctx.shared.borrow().gui.input.is_empty(), "the key after the step is not fed yet");
        drop(hold);
        other.join().unwrap();
    }

    #[test]
    fn the_foreground_window_is_looked_up_among_the_top_level_windows() {
        use crate::win32::kobj::{Kernel, TopLevel};
        let mut k = Kernel::default();
        assert_eq!(k.foreground_top_level(), None);
        k.add_top_level(TopLevel { hwnd: 0x1010, pid: 1, class: "#32770".into(), title: "Save As".into(), message_only: false, owned: false });
        k.set_foreground(1, 0x1010);
        assert_eq!(k.foreground_top_level(), Some(("#32770".into(), "Save As".into())));
        k.set_top_level_title(0x1010, "Open");
        assert_eq!(k.foreground_top_level(), Some(("#32770".into(), "Open".into())));
        k.set_foreground(1, 0x2020);
        assert_eq!(k.foreground_top_level(), None);
    }

    #[test]
    fn idle_rounds_add_up_across_waits_until_the_limit() {
        // #412: NotepadNext's caret timer ends its wait every 500 ms; the
        // rounds of the waits add up all the same.
        let mut gui = GuiState::default();
        assert_eq!(idle_round(&mut gui, 1, None), IdleRound::Wait, "no OTW_IDLE_EXIT: never");
        assert_eq!(gui.wait_idle_rounds, 0);
        for _ in 0..59 {
            assert_eq!(idle_round(&mut gui, 1, Some(60)), IdleRound::Wait);
        }
        assert!(!gui.quit);
        // The 60th: WM_QUIT for the waiting thread, counted as an idle exit.
        assert_eq!(idle_round(&mut gui, 7, Some(60)), IdleRound::Quit);
        assert!(gui.quit && gui.quit_thread == 7 && gui.quit_code == 0);
        assert_eq!((gui.idle_exits, gui.wait_idle_rounds), (1, 0));
        assert_eq!(idle_round(&mut gui, 7, Some(1)), IdleRound::Quit);
        // The third time, after two WM_QUITs it did not end on (a window
        // with unsaved changes asks first), the process ends.
        gui.quit = false;
        assert_eq!(idle_round(&mut gui, 7, Some(1)), IdleRound::End);
        assert!(!gui.quit);
        assert_eq!(gui.idle_exits, 3);
    }

    #[test]
    fn input_makes_the_program_not_idle() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.wait_idle_rounds = 59;
        ctx.shared.borrow_mut().gui.input.push_back(RawInput::Move { x: 1, y: 2 });
        assert!(take_input(&ctx).is_some());
        assert_eq!(ctx.shared.borrow().gui.wait_idle_rounds, 0);
    }

    /// A process of its own (the script goes through the kernel objects
    /// every test shares), 64-bit, its thread 1 with a window shown and
    /// its script played to the end.
    fn shown_x64_program() -> ApiContext {
        let ctx = ApiContext::default();
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        shared.x64 = true;
        shared.gui.script = Some(Default::default());
        shared.gui.windows.push(GuestWindow { hwnd: 0x100c, thread: 1, visible: true, ..Default::default() });
        drop(shared);
        ctx
    }

    #[test]
    fn which_waits_for_messages_count_as_idle() {
        let memory = Sparse(Default::default(), 1);
        let ctx = shown_x64_program();
        // Qt's: endless, no handles, a window shown, the script done.
        assert!(idle_wait_counts(&ctx, &memory, 1, true, 0));
        // A wait with a timeout expects something then; one for handles
        // waits for them (a process, an event another thread sets).
        assert!(!idle_wait_counts(&ctx, &memory, 1, false, 0));
        assert!(!idle_wait_counts(&ctx, &memory, 1, true, 1));
        // A thread without a window shown (another thread's window; a
        // hidden one; a child window only): a background program.
        assert!(!idle_wait_counts(&ctx, &memory, 2, true, 0));
        ctx.shared.borrow_mut().gui.windows[0].visible = false;
        assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
        ctx.shared.borrow_mut().gui.windows[0].visible = true;
        ctx.shared.borrow_mut().gui.windows[0].parent = 0x1000;
        assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
        ctx.shared.borrow_mut().gui.windows[0].parent = 0;
        // A 32-bit program (its script is not fed in this wait), a helper.
        ctx.shared.borrow_mut().x64 = false;
        assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().helper = true;
        assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
        ctx.shared.borrow_mut().helper = false;
        // Script still to play (a timed step under way, a step, input not
        // yet taken): not idle, and what was counted is forgotten.
        ctx.shared.borrow_mut().gui.wait_idle_rounds = 5;
        ctx.shared.borrow_mut().gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(30));
        assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
        assert_eq!(ctx.shared.borrow().gui.wait_idle_rounds, 0);
        ctx.shared.borrow_mut().gui.script_until = None;
        ctx.shared.borrow_mut().gui.script = Some(["k 13".to_string()].into());
        assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
        ctx.shared.borrow_mut().gui.script = Some(Default::default());
        ctx.shared.borrow_mut().gui.input.push_back(RawInput::Move { x: 1, y: 2 });
        assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
        ctx.shared.borrow_mut().gui.input.clear();
        assert!(idle_wait_counts(&ctx, &memory, 1, true, 0));
    }

    // ── #445: a destroyed window's messages ──────────────────────────────
    //
    // Replays of what Windows did (scripts/windows-oracle/deadqueue.c, run
    // 49566864246 on a windows-latest runner): each scene does here what
    // the oracle's case did there and prints the same lines.

    const DEADQUEUE_WINDOWS: &str = include_str!("testdata/deadqueue-windows.txt");
    const DQ_MAIN: u32 = 0x5d0;
    const DQ_T: u32 = 0x5d4;
    const DQ_MSG: u32 = 0x10_0000;
    const WM_APP: u32 = 0x8000;

    /// The oracle's lines of `case` that `keep` keeps, less the messages
    /// Windows' own machinery posts (DWM's 0x031f, 0x0060, registered ones):
    /// the lines this test makes are those.
    fn oracle_lines(case: &str, keep: impl Fn(&str) -> bool) -> Vec<String> {
        let prefix = format!("{case} ");
        DEADQUEUE_WINDOWS
            .lines()
            .filter(|line| line.starts_with(&prefix) && keep(line) && !line.contains("-> 0x"))
            .map(str::to_string)
            .collect()
    }

    fn peeks_and_keys(line: &str) -> bool {
        line.contains(" Peek(") || line.contains(" pump -> WM_") || line.contains("after destroy")
    }

    struct Scene {
        ctx: ApiContext,
        case: &'static str,
        names: Vec<(u32, &'static str)>,
        lines: Vec<String>,
        main: HookedThread,
        t: HookedThread,
    }

    impl Scene {
        fn new(case: &'static str) -> Self {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().main_thread = DQ_MAIN;
            Scene {
                ctx,
                case,
                names: Vec::new(),
                lines: Vec::new(),
                main: HookedThread { thread: DQ_MAIN, ..Default::default() },
                t: HookedThread { thread: DQ_T, ..Default::default() },
            }
        }

        /// A window of thread `thread` (a child of `parent` if not 0),
        /// shown or not.
        fn window(&mut self, hwnd: u32, name: &'static str, thread: u32, parent: u32, shown: bool) {
            let child = if parent != 0 { WS_CHILD } else { 0 };
            self.ctx.shared.borrow_mut().gui.windows.push(GuestWindow {
                hwnd,
                thread,
                parent,
                style: child | if shown { WS_VISIBLE } else { 0 },
                visible: shown,
                class: "DQ".into(),
                wndproc: 0x40_1000,
                width: 50,
                height: 50,
                ..Default::default()
            });
            self.names.push((hwnd, name));
        }

        fn label(&self, hwnd: u32) -> String {
            match self.names.iter().find(|(h, _)| *h == hwnd) {
                _ if hwnd == 0 => "0".into(),
                Some((_, name)) => name.to_string(),
                None => format!("?{hwnd:x}"),
            }
        }

        fn call(&mut self, on_t: bool, name: &str, args: &[u32]) -> u32 {
            let memory = if on_t { &mut self.t } else { &mut self.main };
            dispatch(&self.ctx, memory, &ImportName::ByName(name.into()), args, 0).unwrap().value
        }

        fn taken(&mut self, on_t: bool) -> GuestMessage {
            let memory = if on_t { &mut self.t } else { &mut self.main };
            read_message(memory, DQ_MSG)
        }

        fn message_line(&self, message: &GuestMessage) -> String {
            let name = match message.message {
                WM_KEYDOWN => "WM_KEYDOWN".to_string(),
                WM_KEYUP => "WM_KEYUP".to_string(),
                WM_CHAR => "WM_CHAR".to_string(),
                m if (WM_APP..WM_APP + 100).contains(&m) => format!("WM_APP+{}", m - WM_APP),
                m => format!("0x{m:04x}"),
            };
            let alive = is_window(&self.ctx, message.hwnd) as u32;
            format!("{name} hwnd={} wp={} alive={alive}", self.label(message.hwnd), message.wparam)
        }

        /// deadqueue.c's `drain`: PeekMessage(filter, PM_REMOVE) until
        /// nothing is left.
        fn drain(&mut self, on_t: bool, filter: u32, filter_name: &str) {
            let who = if on_t { "T" } else { "main" };
            self.ctx.shared.borrow_mut().last_error = 0;
            for _ in 0..50 {
                if self.call(on_t, "PeekMessageA", &[DQ_MSG, filter, 0, 0, 1]) == 0 {
                    let error = self.ctx.shared.borrow().last_error;
                    self.lines.push(format!("{} {who} Peek({filter_name}) -> none err={error}", self.case));
                    return;
                }
                let message = self.taken(on_t);
                if message.message == WM_PAINT {
                    self.call(on_t, "ValidateRect", &[message.hwnd, 0]);
                    continue;
                }
                let line = format!("{} {who} Peek({filter_name}) -> {}", self.case, self.message_line(&message));
                self.lines.push(line);
            }
            panic!("{who}'s queue never ran dry");
        }

        /// deadqueue.c's `pump` on the main thread: each key-down is
        /// translated, then "dispatched" to a window procedure that
        /// destroys `victim`.
        fn pump(&mut self, victim: u32) {
            for _ in 0..50 {
                if self.call(false, "PeekMessageA", &[DQ_MSG, 0, 0, 0, 1]) == 0 {
                    return;
                }
                let message = self.taken(false);
                if message.message == WM_PAINT {
                    self.call(false, "ValidateRect", &[message.hwnd, 0]);
                    continue;
                }
                let line = format!("{} main pump -> {}", self.case, self.message_line(&message));
                self.lines.push(line);
                self.call(false, "TranslateMessage", &[DQ_MSG]);
                if message.message == WM_KEYDOWN {
                    self.call(false, "DestroyWindow", &[victim]);
                    let (focus, active) = {
                        let gui = &self.ctx.shared.borrow().gui;
                        (gui.focus_hwnd, gui.active_hwnd)
                    };
                    let line = format!("{}   after destroy: focus={} active={}", self.case, self.label(focus), self.label(active));
                    self.lines.push(line);
                }
            }
            panic!("the pump never ran dry");
        }

        /// A key pressed and (unless `held`) let go, as raw input.
        fn key(&mut self, vk: u32, ch: u32, held: bool) {
            let mut shared = self.ctx.shared.borrow_mut();
            shared.gui.push_input(crate::win32::RawInput::Key { vk, down: true, ch: Some(ch), origin: None, given: None });
            if !held {
                shared.gui.push_input(crate::win32::RawInput::Key { vk, down: false, ch: None, origin: None, given: None });
            }
        }

        fn focus(&mut self, top: u32, control: u32) {
            let mut shared = self.ctx.shared.borrow_mut();
            shared.gui.active_hwnd = top;
            shared.gui.focus_hwnd = control;
        }

        fn matches_oracle(&self, keep: impl Fn(&str) -> bool) {
            assert_eq!(self.lines, oracle_lines(self.case, keep), "case {}", self.case);
        }
    }

    /// Posted to a window, then the window destroyed: the messages leave
    /// the queue (no Peek, with the live window's filter or none, gets
    /// them); the live window's and the thread's own stay. A Peek for the
    /// dead window fails with ERROR_INVALID_WINDOW_HANDLE, (HWND)-1 takes
    /// the thread's messages only, and a post to the dead window fails.
    #[test]
    fn a_destroyed_windows_posted_messages_leave_the_queue() {
        let mut scene = Scene::new("same");
        let (w1, w2) = (0x1_0100, 0x1_0200);
        scene.window(w1, "W1", DQ_MAIN, 0, false);
        scene.window(w2, "W2", DQ_MAIN, 0, false);
        assert_eq!(scene.call(false, "PostMessageA", &[w2, WM_APP + 1, 1, 0]), 1);
        assert_eq!(scene.call(false, "PostMessageA", &[w1, WM_APP + 2, 2, 0]), 1);
        assert_eq!(scene.call(false, "PostThreadMessageA", &[DQ_MAIN, WM_APP + 3, 3, 0]), 1);
        assert_eq!(scene.call(false, "PostMessageA", &[w2, WM_APP + 4, 4, 0]), 1);
        assert_eq!(scene.call(false, "DestroyWindow", &[w2]), 1);
        assert_eq!(scene.call(false, "PostMessageA", &[w2, WM_APP + 5, 5, 0]), 0, "same post to dead W2 -> 0");
        assert_eq!(scene.ctx.shared.borrow().last_error, 1400);
        scene.drain(false, w1, "W1");
        scene.drain(false, w2, "W2dead");
        scene.drain(false, u32::MAX, "-1");
        scene.drain(false, 0, "NULL");
        scene.call(false, "DestroyWindow", &[w1]);
        scene.drain(false, 0, "NULL");
        scene.matches_oracle(|line| line.contains(" Peek("));
    }

    /// A message range that only the dead window's message is in: nothing.
    #[test]
    fn a_destroyed_windows_message_is_not_in_any_range() {
        let mut scene = Scene::new("range");
        let w = 0x1_0300;
        scene.window(w, "R", DQ_MAIN, 0, false);
        scene.call(false, "PostMessageA", &[w, WM_APP + 6, 6, 0]);
        scene.call(false, "DestroyWindow", &[w]);
        let got = scene.call(false, "PeekMessageA", &[DQ_MSG, 0, WM_APP + 6, WM_APP + 6, 1]);
        assert_eq!(got, 0);
        scene.lines.push("range main Peek(NULL,APP+6) -> none err=0".into());
        scene.drain(false, 0, "NULL");
        scene.matches_oracle(|line| line.contains(" Peek("));
    }

    /// Another thread's window: main posts to it, its thread destroys it;
    /// neither thread gets the message. And the other way round.
    #[test]
    fn a_destroyed_windows_messages_are_no_threads() {
        let mut scene = Scene::new("cross");
        let w = 0x1_0400;
        scene.window(w, "T.W", DQ_T, 0, false);
        scene.call(false, "PostMessageA", &[w, WM_APP + 7, 7, 0]);
        scene.call(true, "DestroyWindow", &[w]);
        scene.drain(false, 0, "NULL");
        scene.drain(true, 0, "NULL");
        scene.matches_oracle(|line| line.contains(" Peek("));

        let mut scene = Scene::new("cross2");
        let m = 0x1_0500;
        scene.window(m, "M", DQ_MAIN, 0, false);
        assert_eq!(scene.call(true, "PostMessageA", &[m, WM_APP + 9, 9, 0]), 1);
        scene.call(false, "DestroyWindow", &[m]);
        scene.drain(true, 0, "NULL");
        scene.drain(false, 0, "NULL");
        scene.matches_oracle(|line| line.contains(" Peek("));
    }

    /// A child's message goes with the child when its parent is destroyed.
    #[test]
    fn a_child_destroyed_with_its_parent_takes_its_messages() {
        let mut scene = Scene::new("child");
        let (p, c) = (0x1_0600, 0x1_0604);
        scene.window(p, "P", DQ_MAIN, 0, false);
        scene.window(c, "P.C", DQ_MAIN, p, false);
        scene.call(false, "PostMessageA", &[c, WM_APP + 8, 8, 0]);
        scene.call(false, "DestroyWindow", &[p]);
        scene.drain(false, 0, "NULL");
        scene.matches_oracle(|line| line.contains(" Peek("));
    }

    /// The WM_CHAR TranslateMessage queued for a control whose key-down
    /// then destroyed the form is gone with it (Escape closing a dialog).
    #[test]
    fn a_translated_char_goes_with_the_window_its_key_down_destroyed() {
        let mut scene = Scene::new("translate");
        let (f, c) = (0x1_0700, 0x1_0704);
        scene.window(f, "F", DQ_MAIN, 0, false);
        scene.window(c, "F.C", DQ_MAIN, f, false);
        scene.focus(f, c);
        scene.key(0x1B, 0x1B, true);
        assert_eq!(scene.call(false, "PeekMessageA", &[DQ_MSG, 0, 0, 0, 1]), 1);
        assert_eq!(scene.taken(false).message, WM_KEYDOWN);
        assert_eq!(scene.call(false, "TranslateMessage", &[DQ_MSG]), 1);
        assert!(scene.ctx.shared.borrow().gui.posted.iter().any(|m| m.message == WM_CHAR && m.hwnd == c));
        scene.call(false, "DestroyWindow", &[f]);
        scene.drain(true, 0, "NULL");
        scene.drain(false, 0, "NULL");
        scene.matches_oracle(|line| line.contains(" Peek("));
    }

    /// Escape's key-down destroys the shown, active form that holds the
    /// focus: its WM_CHAR is gone and the key-up goes nowhere (no focus,
    /// no active window). With 'A', key-down and key-up both waiting
    /// before the form goes: the same.
    #[test]
    fn a_key_up_after_its_key_down_destroyed_the_form_is_lost() {
        for (case, top, control, vk, ch) in [("input-form", "F2", "F2.C", 0x1B, 0x1B), ("input-both", "H", "H.C", 0x41, 0x61)] {
            let mut scene = Scene::new(case);
            let (f, c) = (0x1_0800, 0x1_0804);
            scene.window(f, top, DQ_MAIN, 0, true);
            scene.window(c, control, DQ_MAIN, f, true);
            scene.focus(f, c);
            scene.key(vk, ch, false);
            scene.pump(f);
            scene.drain(true, 0, "NULL");
            if case == "input-form" {
                scene.drain(false, 0, "NULL");
            }
            scene.matches_oracle(peeks_and_keys);
        }
    }

    /// A control that destroys itself on a key-down hands the focus to its
    /// form; the key-up goes there, and the WM_CHAR is gone.
    #[test]
    fn a_key_up_after_its_key_down_destroyed_the_focus_goes_to_its_parent() {
        let mut scene = Scene::new("input-self");
        let (g, c) = (0x1_0900, 0x1_0904);
        scene.window(g, "G", DQ_MAIN, 0, true);
        scene.window(c, "G.C", DQ_MAIN, g, true);
        scene.focus(g, c);
        scene.key(0x1B, 0x1B, false);
        scene.pump(c);
        scene.drain(true, 0, "NULL");
        scene.drain(false, 0, "NULL");
        scene.matches_oracle(peeks_and_keys);
    }

    /// The input of #440: the key-up was already routed to the control
    /// (OTW routes a key when a message is looked for, not when it is
    /// taken) when the control went. It goes where Windows would route it
    /// then: the form that has the focus now, else nowhere. Thread B's
    /// PeekMessage(NULL, PM_REMOVE) never gets it.
    #[test]
    fn a_key_up_routed_before_its_window_went_follows_the_focus_or_is_dropped() {
        for (destroy_form, expect) in [(false, Some(0x1_0a00)), (true, None)] {
            let mut scene = Scene::new("routed");
            let (form, control) = (0x1_0a00, 0x1_0a04);
            scene.window(form, "form", DQ_MAIN, 0, true);
            scene.window(control, "control", DQ_MAIN, form, true);
            scene.focus(form, control);
            let up = GuestMessage { hwnd: control, message: WM_KEYUP, wparam: 0x1B, lparam: 0xC001_0001 };
            scene.ctx.shared.borrow_mut().gui.queue.push_back(up);
            scene.ctx.shared.borrow_mut().gui.pending_chars.push_back(GuestMessage { message: WM_CHAR, ..up }.into());
            scene.call(false, "DestroyWindow", &[if destroy_form { form } else { control }]);
            assert_eq!(scene.call(true, "PeekMessageA", &[DQ_MSG, 0, 0, 0, 1]), 0, "not thread B's");
            let gui = &scene.ctx.shared.borrow().gui;
            assert_eq!(gui.queue.iter().map(|m| (m.hwnd, m.message)).collect::<Vec<_>>(), expect.map(|to| (to, WM_KEYUP)).into_iter().collect::<Vec<_>>());
            assert!(gui.pending_chars.is_empty(), "its character is gone");
        }
    }

    #[test]
    fn the_oracle_saw_a_destroyed_windows_messages_leave() {
        // The cases above replay these lines; this one keeps the file
        // honest about what they claim.
        for line in ["same main Peek(W2dead) -> none err=1400", "input-self main pump -> WM_KEYUP hwnd=G wp=27 alive=1", "input-form   after destroy: focus=0 active=0"] {
            assert!(DEADQUEUE_WINDOWS.lines().any(|l| l == line), "{line}");
        }
    }

    #[test]
    fn a_themed_programs_client_edges_are_the_themes_field_border_and_show_the_focus() {
        // #480: a program using comctl32 6 draws edit boxes' (and lists')
        // client edges in the theme: a light outline, the accent while the
        // control has the focus; others keep the classic grey line.
        use crate::win32::uxtheme::look;
        for themed in [false, true] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 200, height: 100, ..Default::default() });
            for (hwnd, y) in [(0x30, 10), (0x31, 40)] {
                ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                    hwnd,
                    parent: 0x20,
                    class: "Edit".into(),
                    style: WS_CHILD | WS_VISIBLE,
                    ex_style: WS_EX_CLIENTEDGE,
                    x: 10,
                    y,
                    width: 100,
                    height: 20,
                    visible: true,
                    ..Default::default()
                });
            }
            focus_window(&ctx, &mut memory, 0x30);
            assert_eq!(ctx.shared.borrow().gui.window(0x30).unwrap().nc_dirty, themed, "drawn again to show the focus");
            for hwnd in [0x30, 0x31] {
                paint_nc(&mut ctx.shared.borrow_mut(), hwnd);
            }
            let top = |ctx: &ApiContext, x: i32, y: i32| ctx.shared.borrow().gdi.surfaces.get(&0x20).unwrap().get(x, y);
            if themed {
                assert_eq!(top(&ctx, 50, 10), Some(crate::win32::theme::accent()), "focused");
                assert_eq!(top(&ctx, 50, 40), Some(look::LINE), "not focused");
                assert_eq!(top(&ctx, 50, 41), Some(look::FIELD), "the inner line");
                // The focus moves: both frames are drawn again.
                ctx.shared.borrow_mut().gui.window_mut(0x30).unwrap().nc_dirty = false;
                focus_window(&ctx, &mut memory, 0x31);
                assert!(ctx.shared.borrow().gui.window(0x30).unwrap().nc_dirty);
                assert!(ctx.shared.borrow().gui.window(0x31).unwrap().nc_dirty);
                for hwnd in [0x30, 0x31] {
                    paint_nc(&mut ctx.shared.borrow_mut(), hwnd);
                }
                assert_eq!(top(&ctx, 50, 10), Some(look::LINE));
                assert_eq!(top(&ctx, 50, 40), Some(crate::win32::theme::accent()));
                ctx.shared.borrow_mut().gui.window_mut(0x30).unwrap().disabled = true;
                paint_nc(&mut ctx.shared.borrow_mut(), 0x30);
                assert_eq!(top(&ctx, 50, 10), Some(look::LINE_DISABLED));
            } else {
                assert_eq!(top(&ctx, 50, 10), Some(0x7A7A7A), "classic, focused or not");
                assert_eq!(top(&ctx, 50, 40), Some(0x7A7A7A));
            }
        }
    }

    /// #729: RealChildWindowFromPoint skips hidden children (and
    /// WS_EX_TRANSPARENT ones), ChildWindowFromPoint does not, and
    /// ChildWindowFromPointEx does what its flags say. Notepad++ keeps
    /// hidden dialogs and editors at (0, 0) of its main window and gives a
    /// toolbar tip's text only when RealChildWindowFromPoint finds its
    /// rebar under the pointer.
    #[test]
    fn real_child_window_from_point_skips_hidden_children() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x40, visible: true, width: 400, height: 300, ..Default::default() });
            for (hwnd, visible, disabled, ex_style, width) in [(0x41, true, false, 0, 400), (0x42, false, false, 0, 200), (0x43, true, true, crate::win32::see_through::WS_EX_TRANSPARENT, 100)] {
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent: 0x40, style: WS_CHILD | if visible { WS_VISIBLE } else { 0 }, visible, disabled, ex_style, width, height: 30, ..Default::default() });
            }
        }
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map(|o| o.value);
        assert_eq!(call(&mut memory, "ChildWindowFromPoint", &[0x40, 10, 10]), Some(0x43), "the topmost, whatever it is");
        assert_eq!(call(&mut memory, "RealChildWindowFromPoint", &[0x40, 10, 10]), Some(0x41), "the hidden and the transparent skipped");
        assert_eq!(call(&mut memory, "RealChildWindowFromPoint", &[0x40, 10, 100]), Some(0x40), "no child there: the parent");
        assert_eq!(call(&mut memory, "RealChildWindowFromPoint", &[0x40, 10, 400]), Some(0), "outside it");
        assert_eq!(call(&mut memory, "ChildWindowFromPointEx", &[0x40, 150, 10, CWP_SKIPDISABLED]), Some(0x42));
        assert_eq!(call(&mut memory, "ChildWindowFromPointEx", &[0x40, 10, 10, CWP_SKIPDISABLED | CWP_SKIPINVISIBLE]), Some(0x41));
    }

    #[test]
    fn track_mouse_event_posts_mouse_leave_once_the_pointer_is_elsewhere() {
        // WinForms' buttons ask TrackMouseEvent(TME_LEAVE) when the pointer
        // comes over them and draw themselves "hot" until WM_MOUSELEAVE:
        // without it a themed button stayed hot after the pointer left
        // (#480).
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        for hwnd in [0x30, 0x31] {
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, visible: true, width: 50, height: 20, ..Default::default() });
        }
        let track = |memory: &mut crate::win32::nt6::testing::Sparse, flags: u32, hwnd: u32| {
            memory.write_u32(0x100, 16).unwrap();
            memory.write_u32(0x104, flags).unwrap();
            memory.write_u32(0x108, hwnd).unwrap();
            track_mouse_event(&ctx, memory, 0x100)
        };
        assert_eq!(track(&mut memory, 2, 0x30), 1);
        let leaves = |ctx: &ApiContext| ctx.shared.borrow().gui.queue.iter().filter(|m| m.message == WM_MOUSELEAVE).map(|m| m.hwnd).collect::<Vec<_>>();
        mouse_left(&mut ctx.shared.borrow_mut().gui, 0x30, true);
        assert_eq!(leaves(&ctx), [], "still over it");
        // TME_QUERY.
        assert_eq!(track(&mut memory, 0x4000_0000, 0), 1);
        assert_eq!((memory.read_u32(0x104), memory.read_u32(0x108)), (Some(2), Some(0x30)));
        mouse_left(&mut ctx.shared.borrow_mut().gui, 0x31, true);
        assert_eq!(leaves(&ctx), [0x30], "left for another window");
        mouse_left(&mut ctx.shared.borrow_mut().gui, 0x20, true);
        assert_eq!(leaves(&ctx), [0x30], "once");
        // Over its frame counts as leaving; TME_CANCEL stops the watch.
        track(&mut memory, 2, 0x31);
        mouse_left(&mut ctx.shared.borrow_mut().gui, 0x31, false);
        assert_eq!(leaves(&ctx), [0x30, 0x31]);
        track(&mut memory, 2, 0x30);
        track(&mut memory, 0x8000_0002, 0x30);
        mouse_left(&mut ctx.shared.borrow_mut().gui, 0x31, true);
        assert_eq!(leaves(&ctx), [0x30, 0x31], "cancelled");
        assert_eq!(track(&mut memory, 2, 0x99), 0, "no such window");
    }

    /// The messages of `kinds` waiting in the program's queue.
    fn queued(ctx: &ApiContext, kinds: &[u32]) -> Vec<(u32, u32)> {
        ctx.shared.borrow().gui.queue.iter().filter(|m| kinds.contains(&m.message)).map(|m| (m.hwnd, m.message)).collect()
    }

    /// TrackMouseEvent with a TRACKMOUSEEVENT at 0x100 (32-bit layout).
    fn track_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, hwnd: u32, time: u32) -> u32 {
        memory.write_u32(0x100, 16).unwrap();
        memory.write_u32(0x104, flags).unwrap();
        memory.write_u32(0x108, hwnd).unwrap();
        memory.write_u32(0x10C, time).unwrap();
        track_mouse_event(ctx, memory, 0x100)
    }

    const LEAVES: [u32; 2] = [WM_MOUSELEAVE, WM_NCMOUSELEAVE];

    #[test]
    fn a_non_client_watch_ends_off_the_frame_with_wm_ncmouseleave() {
        // #699: Firefox draws its caption buttons itself and watches its
        // frame (TME_LEAVE | TME_NONCLIENT): it hears WM_NCMOUSELEAVE once
        // the pointer is off the frame, its own client area included.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        for hwnd in [0x30, 0x31] {
            ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, visible: true, width: 50, height: 20, ..Default::default() });
        }
        assert_eq!(track_at(&ctx, &mut memory, 0x12, 0x30, 0), 1);
        mouse_left(&mut ctx.shared.borrow_mut().gui, 0x30, false);
        assert_eq!(queued(&ctx, &LEAVES), [], "still on its frame");
        // TME_QUERY tells the non-client watch.
        assert_eq!(track_at(&ctx, &mut memory, 0x4000_0000, 0, 0), 1);
        assert_eq!((memory.read_u32(0x104), memory.read_u32(0x108)), (Some(0x12), Some(0x30)));
        mouse_left(&mut ctx.shared.borrow_mut().gui, 0x30, true);
        assert_eq!(queued(&ctx, &LEAVES), [(0x30, WM_NCMOUSELEAVE)], "into its client area");
        // Both watches at once: the pointer leaving the program ends both.
        ctx.shared.borrow_mut().gui.queue.clear();
        track_at(&ctx, &mut memory, 0x02, 0x30, 0);
        track_at(&ctx, &mut memory, 0x12, 0x31, 0);
        assert!(pointer_left_program(&mut ctx.shared.borrow_mut().gui));
        assert_eq!(queued(&ctx, &LEAVES), [(0x30, WM_MOUSELEAVE), (0x31, WM_NCMOUSELEAVE)]);
        assert!(!pointer_left_program(&mut ctx.shared.borrow_mut().gui), "once");
        // TME_CANCEL of the non-client watch leaves the client one.
        ctx.shared.borrow_mut().gui.queue.clear();
        ctx.shared.borrow_mut().gui.pointer_over = None;
        track_at(&ctx, &mut memory, 0x02, 0x30, 0);
        track_at(&ctx, &mut memory, 0x12, 0x30, 0);
        track_at(&ctx, &mut memory, 0x8000_0012, 0x30, 0);
        assert!(pointer_left_program(&mut ctx.shared.borrow_mut().gui));
        assert_eq!(queued(&ctx, &LEAVES), [(0x30, WM_MOUSELEAVE)]);
    }

    #[test]
    fn the_pointer_leaving_for_the_shell_or_another_program_ends_the_watch() {
        // #699: the desktop tells a program when the pointer leaves its
        // windows for the taskbar, the desktop or another program's window;
        // the program's watched window gets WM_MOUSELEAVE, as on Windows.
        let ctx = ApiContext::default();
        framed_window(&ctx);
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
        assert!(route_input(&ctx, &mut program, RawInput::Move { x: 400, y: 300 }));
        assert_eq!(ctx.shared.borrow().gui.pointer_over, Some((0x10, HTCLIENT)));
        assert_eq!(track_at(&ctx, &mut program, 0x02, 0x10, 0), 1);
        assert_eq!(queued(&ctx, &LEAVES), [], "the pointer is over it");
        // Moves not yet routed are dropped: they would bring it back.
        ctx.shared.borrow_mut().gui.input.push_back(RawInput::Move { x: 410, y: 300 });
        ctx.shared.borrow_mut().gui.input.push_back(RawInput::Key { vk: 0x41, down: true, ch: None, origin: None, given: None });
        assert!(pointer_left_program(&mut ctx.shared.borrow_mut().gui));
        assert_eq!(queued(&ctx, &LEAVES), [(0x10, WM_MOUSELEAVE)]);
        assert_eq!(ctx.shared.borrow().gui.input, [RawInput::Key { vk: 0x41, down: true, ch: None, origin: None, given: None }]);
        // A WM_MOUSEMOVE the program takes only now asks again: the
        // pointer is elsewhere, so the leave comes at once.
        ctx.shared.borrow_mut().gui.queue.clear();
        ctx.shared.borrow_mut().gui.input.clear();
        assert_eq!(track_at(&ctx, &mut program, 0x02, 0x10, 0), 1);
        assert_eq!(queued(&ctx, &LEAVES), [(0x10, WM_MOUSELEAVE)]);
        assert_eq!(ctx.shared.borrow().gui.mouse_leave, 0, "nothing watched");
        // Back over it: watched again; a move over none of the program's
        // windows (the desktop under it) ends the watch too.
        ctx.shared.borrow_mut().gui.queue.clear();
        assert!(route_input(&ctx, &mut program, RawInput::Move { x: 400, y: 300 }));
        track_at(&ctx, &mut program, 0x02, 0x10, 0);
        assert_eq!(ctx.shared.borrow().gui.mouse_leave, 0x10);
        assert!(!route_input(&ctx, &mut program, RawInput::Move { x: 5, y: 5 }));
        assert_eq!(queued(&ctx, &LEAVES), [(0x10, WM_MOUSELEAVE)]);
    }

    #[test]
    fn a_window_minimized_or_hidden_under_the_pointer_hears_it_left() {
        // #699: Firefox's minimize button stayed drawn under the pointer
        // after the window was restored: the window went from under the
        // pointer without a WM_MOUSELEAVE.
        let ctx = ApiContext::default();
        framed_window(&ctx);
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
        route_input(&ctx, &mut program, RawInput::Move { x: 400, y: 300 });
        track_at(&ctx, &mut program, 0x02, 0x10, 0);
        ctx.shared.borrow_mut().gui.mouse_leave_nc = 0x10;
        show_window(&ctx, &mut program, 0x10, 6);
        assert_eq!(queued(&ctx, &LEAVES), [(0x10, WM_MOUSELEAVE), (0x10, WM_NCMOUSELEAVE)]);
        assert_eq!(ctx.shared.borrow().gui.pointer_over, Some((0, 0)));
        // Hidden: the same.
        ctx.shared.borrow_mut().gui.queue.clear();
        show_window(&ctx, &mut program, 0x10, 9);
        ctx.shared.borrow_mut().gui.pointer_over = None;
        track_at(&ctx, &mut program, 0x02, 0x10, 0);
        show_window(&ctx, &mut program, 0x10, 0);
        assert_eq!(queued(&ctx, &LEAVES), [(0x10, WM_MOUSELEAVE)]);
    }

    #[test]
    fn a_pointer_resting_on_a_tracked_window_brings_wm_mousehover_once() {
        // TME_HOVER: WM_MOUSEHOVER (client coordinates) once the pointer
        // rests for the hover time; a move within the hover rectangle keeps
        // the wait, one past it starts it again; leaving ends it (#699).
        let ctx = ApiContext::default();
        framed_window(&ctx);
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
        route_input(&ctx, &mut program, RawInput::Move { x: 400, y: 300 });
        assert_eq!(track_at(&ctx, &mut program, 0x01, 0x10, 100), 1);
        // (Its WM_MOUSEMOVE taken.)
        ctx.shared.borrow_mut().gui.queue.clear();
        let hover = ctx.shared.borrow().gui.mouse_hover.expect("tracked");
        assert_eq!((hover.hwnd, hover.nonclient, hover.time, hover.at), (0x10, false, 100, (400, 300)));
        let due = hover.due;
        // The thread waiting for messages wakes then.
        assert_eq!(next_timer_due(&ctx.shared.borrow().gui, 0), Some(due));
        assert!(!messages_for(&ctx.shared.borrow().gui, due - 1, 0));
        assert!(messages_for(&ctx.shared.borrow().gui, due, 0));
        let take = |now| take_hover(&mut ctx.shared.borrow_mut().gui, now, 0, MessageFilter::default(), true);
        assert_eq!(take(due - 1), None);
        // A move within the rectangle: the same wait; past it: again.
        let now = due - 50;
        pointer_moved(&mut ctx.shared.borrow_mut().gui, 0x10, HTCLIENT, 402, 301, now);
        assert_eq!(ctx.shared.borrow().gui.mouse_hover.unwrap().due, due);
        pointer_moved(&mut ctx.shared.borrow_mut().gui, 0x10, HTCLIENT, 410, 305, now);
        let due = now + 100;
        assert_eq!(ctx.shared.borrow().gui.mouse_hover.unwrap().due, due);
        let (cx, cy) = client_screen_origin(&ctx.shared.borrow().gui, 0x10);
        let message = take(due).expect("hover");
        assert_eq!((message.hwnd, message.message, message.lparam), (0x10, WM_MOUSEHOVER, make_long(410 - cx, 305 - cy)));
        assert_eq!(take(due + 1000), None, "once");
        // Its non-client area: WM_NCMOUSEHOVER with the hit-test code and
        // the screen point; ended when the pointer goes elsewhere.
        pointer_moved(&mut ctx.shared.borrow_mut().gui, 0x10, HTCAPTION, 420, 45, now);
        // (As `route_input` keeps it.)
        ctx.shared.borrow_mut().gui.cursor = (420, 45);
        track_at(&ctx, &mut program, 0x11, 0x10, 0xFFFF_FFFF);
        let hover = ctx.shared.borrow().gui.mouse_hover.unwrap();
        assert_eq!((hover.nonclient, hover.time, hover.hit), (true, 400, HTCAPTION));
        let message = take(hover.due).expect("hover");
        assert_eq!((message.message, message.wparam, message.lparam), (WM_NCMOUSEHOVER, HTCAPTION as u32, make_long(420, 45)));
        track_at(&ctx, &mut program, 0x11, 0x10, 0xFFFF_FFFF);
        pointer_left_program(&mut ctx.shared.borrow_mut().gui);
        assert_eq!(ctx.shared.borrow().gui.mouse_hover, None);
    }

    #[test]
    fn the_hover_rectangle_and_time_are_the_systems_and_a_program_may_set_them() {
        // #757: SPI_GETMOUSEHOVERWIDTH / HEIGHT / TIME gave 0 (WinForms'
        // ToolStrip times its tooltips by SystemInformation.MouseHoverTime;
        // a timer interval of 0 is an error). Windows' 4 x 4 and 400 ms.
        let ctx = ApiContext::default();
        framed_window(&ctx);
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
        let spi = |program: &mut DefProgram, action: u32, value: u32, data: u32| {
            dispatch(&ctx, &mut program.memory, &ImportName::ByName("SystemParametersInfoA".into()), &[action, value, data, 0], 0).map(|o| o.value)
        };
        for (action, want) in [(0x62, 4), (0x64, 4), (0x66, 400)] {
            program.memory.write_u32(0x2000, 0xAAAA).unwrap();
            assert_eq!(spi(&mut program, action, 0, 0x2000), Some(1));
            assert_eq!(program.memory.read_u32(0x2000), Some(want), "{action:#x}");
        }
        // HOVER_DEFAULT and 0 (as Wine takes it) are the system's time.
        route_input(&ctx, &mut program, RawInput::Move { x: 400, y: 300 });
        for asked in [0xFFFF_FFFF, 0] {
            track_at(&ctx, &mut program, 0x01, 0x10, asked);
            assert_eq!(ctx.shared.borrow().gui.mouse_hover.unwrap().time, 400);
        }
        // A program sets them (SPI_SETMOUSEHOVERTIME, WIDTH: uiParam).
        assert_eq!(spi(&mut program, 0x67, 1000, 0), Some(1));
        assert_eq!(spi(&mut program, 0x63, 20, 0), Some(1));
        spi(&mut program, 0x66, 0, 0x2000);
        assert_eq!(program.memory.read_u32(0x2000), Some(1000));
        track_at(&ctx, &mut program, 0x01, 0x10, 0xFFFF_FFFF);
        let hover = ctx.shared.borrow().gui.mouse_hover.unwrap();
        assert_eq!(hover.time, 1000);
        // Ten pixels across a 20-wide rectangle keep the wait; 2 down of
        // its 4 too, 3 not.
        pointer_moved(&mut ctx.shared.borrow_mut().gui, 0x10, HTCLIENT, hover.at.0 + 10, hover.at.1 + 2, hover.due - 10);
        assert_eq!(ctx.shared.borrow().gui.mouse_hover.unwrap().due, hover.due);
        pointer_moved(&mut ctx.shared.borrow_mut().gui, 0x10, HTCLIENT, hover.at.0, hover.at.1 + 3, hover.due - 10);
        assert_eq!(ctx.shared.borrow().gui.mouse_hover.unwrap().due, hover.due - 10 + 1000);
    }

    #[test]
    fn only_the_taskbar_brings_a_minimized_window_back() {
        // #698: Firefox minimized came back on its own when another
        // program started or a dialog of the shell's closed. Windows
        // activates a minimized window without restoring it, and never
        // gives the activation back to one.
        let ctx = ApiContext::default();
        framed_window(&ctx);
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
        show_window(&ctx, &mut program, 0x10, 6);
        assert!(!activate_again(&mut ctx.shared.borrow_mut().gui, 0x10), "a shell dialog closing");
        assert_eq!(ctx.shared.borrow().gui.pending_activate, None);
        // Another process's SetForegroundWindow: activated, still minimized.
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.pending_activate = Some(0x10);
            shared.gui.pending_restore = false;
        }
        program.sent.clear();
        let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
        assert!(ctx.shared.borrow().gui.window(0x10).unwrap().minimized);
        assert!(!program.sent.iter().any(|m| m.1 == WM_SYSCOMMAND || m.1 == WM_QUERYOPEN), "{:x?}", program.sent);
        assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0x10);
        // The taskbar's: restored.
        activate_from_taskbar(&mut ctx.shared.borrow_mut().gui, 0x10);
        let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
        assert!(!ctx.shared.borrow().gui.window(0x10).unwrap().minimized);
        assert!(!ctx.shared.borrow().gui.pending_restore);
        // A window that is not minimized is activated again.
        assert!(activate_again(&mut ctx.shared.borrow_mut().gui, 0x10));
        assert_eq!(ctx.shared.borrow().gui.pending_activate, Some(0x10));
        assert!(!ctx.shared.borrow().gui.pending_restore);
    }

    #[test]
    fn a_minimized_foreground_window_is_the_foreground_no_longer() {
        // #698: the shell gave the foreground back to the window that had
        // it before its Run box, a minimized one, and restored it.
        let _foreground = crate::win32::foreground::TEST_FOREGROUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // A process the kernel knows, so the foreground is its window's
        // until that is minimized: one it does not know counts as ended,
        // and the next window any other test shows takes the foreground
        // from it (#874: an invented pid here, and now and then the
        // foreground read below was another test's window).
        let ctx = own_process();
        let pid = ctx.shared.borrow().pid;
        framed_window(&ctx);
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
        let foreground = || {
            let fg = crate::win32::foreground::current();
            (fg.pid, fg.hwnd)
        };
        crate::win32::foreground::set_by_user(pid, 0x10);
        assert_eq!(foreground(), (pid, 0x10));
        show_window(&ctx, &mut program, 0x10, 6);
        // (No window has it then, so another test's may have taken it by
        // now: only that it is not this one is this test's to say.)
        assert_ne!(foreground(), (pid, 0x10));
        end_process(&ctx);
    }

    #[test]
    fn the_window_activated_when_a_program_ends_is_the_top_one_not_minimized() {
        // #698: the next program's first window, minimized or not, was
        // activated (and restored) when the foreground program ended.
        let mut gui = GuiState::default();
        for (hwnd, minimized) in [(0x10, false), (0x20, false), (0x30, true)] {
            gui.windows.push(GuestWindow { hwnd, visible: true, minimized, width: 100, height: 100, ..Default::default() });
        }
        gui.windows.push(GuestWindow { hwnd: 0x40, visible: true, style: WS_CHILD, parent: 0x10, width: 10, height: 10, ..Default::default() });
        assert_eq!(gui.window_to_activate_next(), Some(0x20));
        gui.windows[1].minimized = true;
        assert_eq!(gui.window_to_activate_next(), Some(0x10));
        gui.windows[0].minimized = true;
        assert_eq!(gui.window_to_activate_next(), None, "every one minimized: none");
    }

    /// #727: a W window's caption past the code page ("Zażółć 😀 漢字"
    /// from SetWindowTextW, Notepad++'s file names) is laid out as
    /// TextOutW lays it out, the face for what it has and the rest linked,
    /// and drawn so, not as the code page's '?'s; cut with "..." where the
    /// room before the caption's buttons ends; a title the code page
    /// holds is drawn as before.
    #[test]
    fn a_captions_title_past_the_code_page_is_drawn_with_its_own_glyphs() {
        use crate::win32::ttfont::FaceLine;
        let db = crate::win32::fonts::db();
        if !["DejaVu Sans", "Droid Sans Fallback", "Noto Emoji"].iter().all(|f| db.family_index(f).is_some()) {
            eprintln!("skipping: the fonts folder lacks OTW's linked fonts");
            return;
        }
        let ctx = ApiContext::default();
        let style = WS_CAPTION | WS_SYSMENU | WS_VISIBLE;
        let window = |title: &str, width: i32| crate::win32::GuestWindow { hwnd: 0x20, title: title.into(), style, visible: true, width, height: 100, ..Default::default() };
        let name = "Zażółć 😀 漢字.txt - Notepad++";
        let units: Vec<u16> = name.encode_utf16().collect();
        let face = gfx::pick_face(13, false);
        {
            let shared = ctx.shared.borrow();
            assert!(caption_title(&shared, &window("Okno", 400)).is_none(), "the code page's title as bytes");
            let Some(FaceLine::Mixed(mixed)) = caption_title(&shared, &window(name, 400)) else { panic!("laid out with linked fonts") };
            assert_eq!(mixed.units, units.len(), "whole");
            let lf = crate::win32::gdi::LogFont { height: face.height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: Vec::new() };
            assert_eq!(mixed.advances, crate::win32::gdi::mixed::layout(&ctx, face, &lf, 0, &units).advances, "as TextOutW lays it out");
            // Too wide for its room: cut whole characters, "..." after.
            let Some(FaceLine::Mixed(cut)) = caption_title(&shared, &window(name, 150)) else { panic!() };
            assert!(cut.units < units.len());
            let (close, max, min) = caption_buttons(&window(name, 150));
            let room = min.or(max).or(close).unwrap().left - 2 - (frame_width(style, 0) + 20);
            assert!(cut.width() <= room, "{} in {room}", cut.width());
        }
        let shot = |title: &str| {
            ctx.shared.borrow_mut().gui.windows.retain(|w| w.hwnd != 0x20);
            ctx.shared.borrow_mut().gui.windows.push(window(title, 400));
            paint_nc(&mut ctx.shared.borrow_mut(), 0x20);
            let shared = ctx.shared.borrow();
            let surface = shared.gdi.surfaces.get(&0x20).unwrap();
            (0..CAPTION_HEIGHT).flat_map(|y| (0..300).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y).unwrap_or(0)).collect::<Vec<u32>>()
        };
        let whole = shot(name);
        let code_page = shot(&crate::win32::unicode::ansi_to_string(&crate::win32::unicode::wide_to_ansi(&units)));
        assert_ne!(whole, code_page, "drawn with its own glyphs, not '?'");
        assert_eq!(shot("Okno"), shot("Okno"));
    }

    /// A module at `base` whose resources hold one RT_STRING block, number
    /// `block`, with `entries` (ids (block - 1) * 16 on).
    fn string_table_module(memory: &mut dyn GuestMemory, base: u32, block: u32, entries: &[&str]) {
        let mut data = Vec::new();
        for index in 0..16 {
            let units: Vec<u16> = entries.get(index).map(|text| text.encode_utf16().collect()).unwrap_or_default();
            data.extend((units.len() as u16).to_le_bytes());
            data.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        }
        super::resource_module(memory, base, 6, block, &data);
    }

    /// #767: LoadStringW gives a string table entry's UTF-16 whole (text
    /// past any code page included), cut to the buffer and NUL-terminated,
    /// returning its length in units; with a buffer length of 0 a pointer to
    /// the read-only text in the resource, pointer-sized, and the entry's
    /// whole length. A 32- and a 64-bit process alike.
    #[test]
    fn load_string_w_gives_the_entry_whole() {
        use crate::kernel::pe::ImportName;
        const BASE: u32 = 0x40_0000;
        let polish = "Zażółć gęślą jaźń 漢字 😀";
        let units: Vec<u16> = polish.encode_utf16().collect();
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(ptr_size);
            // Ids 16-18: block 2.
            string_table_module(&mut memory, BASE, 2, &[polish, "", "OK"]);
            let load = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
                crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
            };
            assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 16, 0x9000, 100]), units.len() as u32, "{ptr_size}: the length in UTF-16 units");
            assert_eq!(crate::win32::unicode::read_wstr(&mut memory, 0x9000), units, "{ptr_size}: whole, not through the code page");
            // Cut to the buffer (one unit kept for the NUL).
            assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 16, 0x9400, 5]), 4);
            assert_eq!(memory.read_bytes(0x9400, 10).unwrap(), [b'Z', 0, b'a', 0, 0x7C, 0x01, 0xF3, 0, 0, 0]);
            // A buffer length of 0: where the text is in the resource.
            let _ = memory.write_bytes(0x9800, &[0xEE; 8]);
            assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 16, 0x9800, 0]), units.len() as u32);
            let pointer = if ptr_size == 8 { memory.read_u64(0x9800).unwrap() } else { u64::from(memory.read_u32(0x9800).unwrap()) };
            assert_eq!(pointer, u64::from(BASE + 0x2002), "{ptr_size}: the first entry's text, after its length");
            if ptr_size == 4 {
                assert_eq!(memory.read_u32(0x9804), Some(0xEEEE_EEEE), "4 bytes only in a 32-bit process");
            }
            assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 18, 0x9800, 0]), 2);
            let third = BASE + 0x2000 + 2 + 2 * units.len() as u32 + 2 + 2;
            assert_eq!(memory.read_u32(0x9800), Some(third));
            // An empty entry or none: 0 and an empty string.
            let _ = memory.write_bytes(0x9c00, &[0xEE; 4]);
            assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 17, 0x9c00, 10]), 0);
            assert_eq!(memory.read_bytes(0x9c00, 2).unwrap(), [0, 0]);
            assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 40, 0x9c00, 10]), 0, "no such block");
            assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 40, 0x9c00, 0]), 0);
            assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 16, 0, 10]), 0, "no buffer");
            // LoadStringA still gives the code page's text, best fits
            // for what it lacks (#777).
            assert_eq!(load(&mut memory, "LoadStringA", &[BASE, 18, 0xa000, 10]), 2);
            assert_eq!(crate::win32::read_cstr(&mut memory, 0xa000), b"OK");
            let ansi = crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &units);
            assert_eq!(load(&mut memory, "LoadStringA", &[BASE, 16, 0xa000, 100]), ansi.len() as u32);
            assert_eq!(crate::win32::read_cstr(&mut memory, 0xa000), ansi);
        }
    }

    /// PSHEET.EXE's string table (psheet.rc until #1048, ids 101 to
    /// 103: Polish, Japanese, an emoji) read as the guest reads it
    /// (psheet.c until #1048, #767), with what it prints on Windows:
    /// "loadstring 101 17 same", "loadstring 102 8 same", "loadstring 103
    /// 10 same", "loadstringcut 4 same" (a 5-unit buffer), "loadstringptr
    /// 10 same" (no buffer: a pointer to the resource's text),
    /// "loadstringmissing 0". Both layouts.
    #[test]
    fn psheets_string_table_is_read_whole_by_load_string_w() {
        use crate::kernel::pe::ImportName;
        const BASE: u32 = 0x40_0000;
        let strings = ["Zażółć gęślą jaźń", "日本語のテキスト", "Emoji 😀 ✓"];
        let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(ptr_size);
            // Ids 96 to 111 are block 7: 101 its sixth entry.
            string_table_module(&mut memory, BASE, 7, &["", "", "", "", "", strings[0], strings[1], strings[2]]);
            let load = |memory: &mut crate::win32::nt6::testing::Sparse, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName("LoadStringW".into()), args, 0).unwrap().value;
            for (id, (text, length)) in (101..).zip(strings.into_iter().zip([17, 8, 10])) {
                let _ = memory.write_bytes(0x9000, &[0xEE; 128]);
                assert_eq!(load(&mut memory, &[BASE, id, 0x9000, 64]), length, "{ptr_size}: loadstring {id}");
                assert_eq!(crate::win32::unicode::read_wstr(&mut memory, 0x9000), units(text), "{ptr_size}: loadstring {id}");
            }
            let _ = memory.write_bytes(0x9000, &[0xEE; 128]);
            assert_eq!(load(&mut memory, &[BASE, 101, 0x9000, 5]), 4, "{ptr_size}: loadstringcut");
            assert_eq!(crate::win32::unicode::read_wstr(&mut memory, 0x9000), units("Zażó"), "{ptr_size}: loadstringcut");
            let _ = memory.write_bytes(0x9800, &[0; 8]);
            assert_eq!(load(&mut memory, &[BASE, 103, 0x9800, 0]), 10, "{ptr_size}: loadstringptr");
            let pointer = memory.read_u32(0x9800).unwrap();
            let text: Vec<u16> = memory.read_bytes(pointer, 20).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            assert_eq!(text, units(strings[2]), "{ptr_size}: loadstringptr, the text in the resource");
            assert_eq!(load(&mut memory, &[BASE, 999, 0x9000, 64]), 0, "{ptr_size}: loadstringmissing");
        }
    }

    #[test]
    fn a_string_tables_entries_are_found_by_their_lengths() {
        let block: Vec<u8> = [&[1u8, 0, b'A', 0][..], &[0, 0], &[2, 0, b'B', 0, b'C', 0]].concat();
        assert_eq!(super::string_table_entry(&block, 0), Some((2, vec![u16::from(b'A')])));
        assert_eq!(super::string_table_entry(&block, 1), Some((6, vec![])));
        assert_eq!(super::string_table_entry(&block, 2), Some((8, vec![u16::from(b'B'), u16::from(b'C')])));
        assert_eq!(super::string_table_entry(&block, 3), None, "past the block");
        assert_eq!(super::string_table_entry(&block[..9], 2), None, "cut short");
    }

    /// The MIRROR guest's "MirrorCtl 0: WM_WINDOWPOSCHANGED 520,110
    /// 200x100 flags 0815" (#844; Windows Server 2022 and 2025, run
    /// 50324295889): MoveWindow of a framed top-level window to another
    /// place, its size kept, is SetWindowPos with SWP_NOZORDER |
    /// SWP_NOACTIVATE, and WM_WINDOWPOSCHANGED adds SWP_NOSIZE |
    /// SWP_NOCLIENTSIZE for the size that stayed.
    #[test]
    fn move_window_of_a_framed_window_says_what_did_not_change() {
        let ctx = ApiContext::default();
        let mut program = pos_program(&ctx, true);
        // WS_OVERLAPPEDWINDOW at 520,100, 200 x 100, shown.
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x30, class: "MirrorCtl".into(), style: FRAME_WINDOW, wndproc: PROGRAM_PROC, visible: true, x: 520, y: 100, width: 200, height: 100, ..Default::default() });
        let moved = crate::win32::dispatch_with_memory(&ctx, &mut program, "USER32.dll", &crate::kernel::pe::ImportName::ByName("MoveWindow".into()), &[0x30, 520, 110, 200, 100, 1], 0).map(|o| o.value);
        assert_eq!(moved, Some(1));
        let pos: Vec<_> = program.seen.iter().filter(|m| m.0 == WM_WINDOWPOSCHANGING || m.0 == WM_WINDOWPOSCHANGED).copied().collect();
        assert_eq!(pos, [(WM_WINDOWPOSCHANGING, (520, 110, 200, 100), 0x14), (WM_WINDOWPOSCHANGED, (520, 110, 200, 100), 0x815)]);
    }

    /// The MIRROR guest's "a child keeps its place from the parent's
    /// right edge, with no WM_MOVE" and "made narrower with SWP_NOMOVE:
    /// its left edge moves, WM_MOVE says so" (#822, #901; Windows Server
    /// 2022 and 2025, run 50310332519): a bordered child at x 10, 90
    /// wide, of a mirrored window 400 wide. The window made 420 wide
    /// with SWP_NOMOVE: the child is 20 further right on the screen and
    /// is sent nothing. The child made 80 wide with SWP_NOMOVE: its x
    /// stays 10, so its left edge on the screen moves from 300 to 310;
    /// WM_WINDOWPOSCHANGED says 310 and one WM_MOVE says 311 (its client
    /// area, inside the border). An unmirrored parent's child made
    /// narrower is sent no WM_MOVE.
    #[test]
    fn a_mirrored_parents_child_made_narrower_is_sent_wm_move_and_none_when_its_parent_is_resized() {
        let ctx = ApiContext::default();
        let mut program = pos_program(&ctx, true);
        let lay_out = |ex_style: u32| {
            let gui = &mut ctx.shared.borrow_mut().gui;
            let parent = gui.window_mut(0x10).unwrap();
            (parent.ex_style, parent.width) = (ex_style, 400);
            let child = gui.window_mut(0x20).unwrap();
            (child.ex_style, child.style, child.x, child.width) = (ex_style, WS_CHILD | WS_BORDER, 10, 90);
        };
        lay_out(rtl::WS_EX_LAYOUTRTL);
        let across = || {
            let rect = window_screen_rect(&ctx.shared.borrow().gui, 0x20);
            (rect.left, rect.right)
        };
        assert_eq!(across(), (400, 490));
        // SetWindowPos(parent, 0, 0, 0, 420, 300, SWP_NOMOVE | SWP_NOZORDER).
        set_window_pos(&ctx, &mut program, 0x10, 0, 0, 0, 420, 300, 0x6);
        assert_eq!(across(), (420, 510), "from the parent's right edge");
        // (The parent's own pair; the child's WINDOWPOS would be 10 or
        // 320 across and 90 wide.)
        assert_eq!(program.seen.iter().filter(|m| m.0 == WM_MOVE || m.1 .2 == 90).count(), 0, "the child is sent nothing: {:?}", program.seen);
        // Back at 100,100, 400 wide, as the guest puts it.
        set_window_pos(&ctx, &mut program, 0x10, 0, 100, 100, 400, 300, 0x4);
        program.seen.clear();
        // SetWindowPos(child, 0, 0, 0, 80, 24, SWP_NOMOVE | SWP_NOZORDER).
        set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 80, 24, 0x6);
        assert_eq!(ctx.shared.borrow().gui.window(0x20).map(|w| (w.x, w.width)), Some((10, 80)), "its own x as it was");
        assert_eq!(across(), (410, 490));
        let changed: Vec<_> = program.seen.iter().filter(|m| m.0 == WM_WINDOWPOSCHANGED).map(|m| m.1).collect();
        assert_eq!(changed, [(310, 10, 80, 24)], "WM_WINDOWPOSCHANGED in device units");
        let moves: Vec<_> = program.seen.iter().filter(|m| m.0 == WM_MOVE).map(|m| (m.1 .0, m.1 .1)).collect();
        assert_eq!(moves, [(311, 11)], "one WM_MOVE, the client area's left edge");
        // Left to right, the left edge stays: no WM_MOVE.
        lay_out(0);
        program.seen.clear();
        set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 80, 24, 0x6);
        assert_eq!(program.seen.iter().filter(|m| m.0 == WM_MOVE).count(), 0, "{:?}", program.seen);
        assert_eq!(program.seen.iter().filter(|m| m.0 == WM_WINDOWPOSCHANGED).map(|m| m.1).collect::<Vec<_>>(), [(10, 10, 80, 24)]);
    }

    /// The MIRROR guest's "a mirrored window's own horizontal scroll bar
    /// runs right to left" (#821, #901; Windows Server 2022 and 2025,
    /// run 50310332519): a WS_HSCROLL child at 10,40, 150 x 40, of a
    /// mirrored window at 100,100, 400 wide, is the screen's 340..490, y
    /// 140..180, its bar its last rows (0..100, page 10, at 50). A click
    /// 8 from its right edge on the bar is WM_HSCROLL SB_LINELEFT then
    /// SB_ENDSCROLL, lParam 0; 8 from its left edge SB_LINERIGHT then
    /// SB_ENDSCROLL: four in all. Left to right, the other way round.
    #[test]
    fn a_click_on_a_mirrored_windows_own_horizontal_bar_scrolls_from_its_right() {
        const SCROLLED: u32 = 0x20;
        let codes = |ex_style: u32| {
            let ctx = ApiContext::default();
            {
                let gui = &mut ctx.shared.borrow_mut().gui;
                gui.windows.push(GuestWindow { hwnd: 0x10, class: "MirrorCtl".into(), style: WS_POPUP | WS_VISIBLE, ex_style, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
                gui.windows.push(GuestWindow {
                    hwnd: SCROLLED,
                    parent: 0x10,
                    class: "MirrorCtl".into(),
                    style: WS_CHILD | WS_VISIBLE | WS_HSCROLL,
                    ex_style,
                    wndproc: PROGRAM_PROC,
                    visible: true,
                    x: 10,
                    y: 40,
                    width: 150,
                    height: 40,
                    scroll: [(0, 100, 50, 10), (0, 0, 0, 0)],
                    ..Default::default()
                });
            }
            let on_screen = window_screen_rect(&ctx.shared.borrow().gui, SCROLLED);
            let mut program = Program::default();
            for x in [on_screen.right - 8, on_screen.left + 8] {
                let y = on_screen.bottom - 8;
                let window = ctx.shared.borrow().gui.window(SCROLLED).cloned().unwrap();
                assert_eq!(nc_hit_test(&window, x - on_screen.left, y - on_screen.top), HTHSCROLL);
                // (WM_NCLBUTTONDOWN's lParam is the screen's point.)
                def_window_proc(&ctx, &mut program, SCROLLED, WM_NCLBUTTONDOWN, HTHSCROLL as u32, make_long(x, y));
            }
            (on_screen, program.sent.iter().filter(|m| m.1 == WM_HSCROLL).map(|m| (m.0, m.2, m.3)).collect::<Vec<_>>())
        };
        const SB_LINELEFT: u32 = 0;
        const SB_LINERIGHT: u32 = 1;
        const SB_ENDSCROLL: u32 = 8;
        let (on_screen, mirrored) = codes(rtl::WS_EX_LAYOUTRTL);
        assert_eq!((on_screen.left, on_screen.right, on_screen.top, on_screen.bottom), (340, 490, 140, 180));
        assert_eq!(mirrored, [(SCROLLED, SB_LINELEFT, 0), (SCROLLED, SB_ENDSCROLL, 0), (SCROLLED, SB_LINERIGHT, 0), (SCROLLED, SB_ENDSCROLL, 0)]);
        let (on_screen, plain) = codes(0);
        assert_eq!((on_screen.left, on_screen.right), (110, 260));
        assert_eq!(plain, [(SCROLLED, SB_LINERIGHT, 0), (SCROLLED, SB_ENDSCROLL, 0), (SCROLLED, SB_LINELEFT, 0), (SCROLLED, SB_ENDSCROLL, 0)]);
    }
}
