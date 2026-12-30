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
    win32::gdi::{self, sys_color, DcTarget, SYSBRUSH_BASE},
    win32::gfx::{self, Rect, Region, Rgb, Surface, Target},
    win32::{
        caret,
        name_of, ApiContext, ApiOutcome, GuestClass, GuestHook, GuestMemory,
        GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SharedState,
    },
};
use crate::win32::keystate::side_state;
// (The tests' reader; the code reads strings whole, #2180.)
#[cfg(test)]
use crate::win32::read_cstr;
#[cfg(test)]
use crate::win32::gdi::read_rect;

pub const DESKTOP_HWND: u32 = 0x0000_0010;

/// Mirrored windows' layout (#811).
pub mod rtl;
pub mod scrollinfo;
#[cfg(test)]
mod broadcast_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod text_high_tests;
#[cfg(test)]
mod hook_mdi_high_tests;
#[cfg(test)]
mod load_high_tests;
#[cfg(test)]
mod sendmsg_tests;
#[cfg(test)]
mod threadend_tests;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod capture_tests;
#[cfg(test)]
mod drag2272_tests;
#[cfg(test)]
mod held2510_tests;
#[cfg(test)]
mod movesize_tests;
#[cfg(test)]
mod drawstate_tests;
#[cfg(test)]
mod gray_high_tests;
mod geometry;
mod painting;
mod zoom;
mod hover;
mod iconmetrics;
mod sysparams;
mod appbar;
mod sessionparams;
pub mod session_small;
pub mod ddepack;
mod framemetrics;
mod fontmetrics;
mod wheel;
mod send;
mod hooks;
mod invalidate;
mod classes;
// Which class a name means to a module (#2716).
mod class_lookup;
#[cfg(test)]
mod class2716_tests;
pub mod classmenu;
#[cfg(test)]
mod classmenu_tests;
mod create;
/// The default IME windows (#2647).
mod ime;
pub use ime::default_window as default_ime_window;
#[cfg(test)]
mod ime_tests;
// A child's own part of its non-client area (#2804).
mod ncinside;
pub mod create_names;
pub mod long_index;
mod destroy;
mod show;
mod owned_order;
mod last_popup;
mod placement;
#[cfg(test)]
mod placement_tests;
mod redraw;
pub use redraw::{style_visible, WM_SETREDRAW};
mod focus;
mod windowpos;
mod defwndproc;
mod input;
pub mod hittest;
#[cfg(test)]
mod hittest_tests;
mod fetch;
/// A timer's procedure and the exceptions in it (#2625).
pub mod timerproc;
#[cfg(test)]
pub(in crate::win32) mod timerproc_cases;
#[cfg(test)]
mod timerproc_tests;
mod repeats;
mod script;
mod rawinput;
mod tracking;
mod resources;
mod load_bitmap;
#[cfg(test)]
mod load_bitmap_tests;
#[cfg(test)]
mod dib_section_load_tests;
pub(crate) use load_bitmap::copy_bitmap;
// The system's own bitmaps, OBM_... (#2717).
mod system_bitmaps;
#[cfg(test)]
mod system_bitmaps_tests;
mod api;
mod dispatch;
mod scroll;
#[cfg(test)]
mod scroll_tests;
/// The scroll bar functions with SB_CTL, messages to the window (#2392).
pub(in crate::win32) mod scrollctl;
#[cfg(test)]
mod scrollctl_tests;
pub mod bar_colours;
mod keptbits;
pub mod dwm_drawn;
#[cfg(test)]
mod dwm_drawn_tests;
pub mod mdi;
pub mod mdi_scroll;
#[cfg(test)]
mod mdi_scroll_tests;
pub mod mdi_more;
#[cfg(test)]
mod mdi_more_tests;
#[cfg(test)]
mod mdi_bar_tests;
mod mdi_keys;
#[cfg(test)]
mod mdi_keys_tests;
#[cfg(test)]
mod ncmouse_tests;
mod arrange;
mod affinity;
mod composition;
#[cfg(test)]
mod composition_tests;
#[cfg(test)]
mod arrange_tests;
#[cfg(test)]
mod mdi_tests;
pub use self::{geometry::*, painting::*, zoom::Zoom, hover::*, iconmetrics::*, sysparams::*, appbar::{sh_app_bar_message, taskbar_rect, AppBar}, sessionparams::*, framemetrics::*, fontmetrics::*, wheel::*, send::*, hooks::*, invalidate::*, classes::*, class_lookup::{class_of_window, class_of_window_mut}, create::*, destroy::*, show::*, focus::*, windowpos::*, defwndproc::*, input::*, hittest::*, fetch::*, script::*, rawinput::*, tracking::*, resources::*, api::*, scroll::*, last_popup::*};
use self::dispatch::*;
#[cfg(test)]
mod message_tests;
#[cfg(test)]
mod screen_tests;
#[cfg(test)]
mod foreign_dc_tests;
#[cfg(test)]
mod covers_tests;
#[cfg(test)]
mod dwmframe_tests;
#[cfg(test)]
mod affinity_tests;
/// What shows of a window made layered before it is given a look (#2120).
#[cfg(test)]
mod layered_tests;
/// RegisterSuspendResumeNotification and RegisterPointerDeviceNotifications (#2132).
#[cfg(test)]
mod powernotify_tests;
/// The script goes on in a modal loop of a second thread (#2976).
#[cfg(test)]
mod modal_script_tests;
#[cfg(test)]
mod find_tests;
#[cfg(test)]
mod props_tests;
#[cfg(test)]
mod stacking_tests;
#[cfg(test)]
#[path = "user/owned_order_tests.rs"]
mod owned_order_tests;
#[cfg(test)]
#[path = "user/last_popup_tests.rs"]
mod last_popup_tests;
#[cfg(test)]
#[path = "user/shell_switch_tests.rs"]
mod shell_switch_tests;
#[cfg(test)]
mod started_front_tests;
#[cfg(test)]
mod setparent_tests;
#[cfg(test)]
mod cursor_tests;
#[cfg(test)]
mod icon_indirect_tests;
/// Program-made icons' AND and XOR planes, and drawing them (#2081).
pub mod icon_planes;
#[cfg(test)]
mod icon_planes_tests;
/// Icons as captions, the taskbar and controls show them, by their
/// planes where OTW keeps them (#2111).
pub mod icon_shown;
#[cfg(test)]
mod icon_shown_tests;
/// The system's cursors' planes and origins for GetIconInfo (#2142).
pub mod system_cursor_planes;
#[cfg(test)]
mod system_cursor_planes_tests;
#[cfg(test)]
mod icon_files_tests;
#[cfg(test)]
mod icon_origin_tests;
#[cfg(test)]
mod icon_loaded_tests;
#[cfg(test)]
mod icon_high_tests;
#[cfg(test)]
mod resources_high_tests;
#[cfg(test)]
mod thread_tests;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
mod windowpos_tests;
#[cfg(test)]
mod activation_tests;
#[cfg(test)]
mod handed_owner_tests;
#[cfg(test)]
mod started_chain_tests;
#[cfg(test)]
mod refused_front_tests;
#[cfg(test)]
mod minimize_tests;
#[cfg(test)]
mod minmax1855_tests;
#[cfg(test)]
mod zoom2891_tests;
#[cfg(test)]
mod vis2303_tests;
#[cfg(test)]
mod redraw2901_tests;
#[cfg(test)]
mod eraseflag3004_tests;
#[cfg(test)]
mod hide2392_tests;
#[cfg(test)]
mod nccreate2797_tests;
#[cfg(test)]
mod threads2392_tests;
#[cfg(test)]
mod timers2624_tests;
#[cfg(test)]
mod layered2393_tests;
#[cfg(test)]
mod keyboard_tests;
#[cfg(test)]
mod altkeys2233_tests;
#[cfg(test)]
mod altmenu2286_tests;
#[cfg(test)]
mod popid2720_tests;
#[cfg(test)]
mod repeats2287_tests;
#[cfg(test)]
mod keyboard2077_tests;
#[cfg(test)]
mod keyboard3007_tests;
#[cfg(test)]
mod keyboard2088_tests;
#[cfg(test)]
mod keyboard2097_tests;
#[cfg(test)]
mod script_tests;
#[cfg(test)]
mod deadqueue_tests;
#[cfg(test)]
mod hover_tests;
#[cfg(test)]
mod iconmetrics_tests;
#[cfg(test)]
mod sysparams_tests;
#[cfg(test)]
mod framemetrics_tests;
#[cfg(test)]
mod sessionparams_tests;
#[cfg(test)]
mod resource_tests;
/// IsTopLevelWindow (#2198).
#[cfg(test)]
mod toplevel_tests;
/// GetQueueStatus: the kinds of message waiting and new (#2204).
pub mod queuestatus;
#[cfg(test)]
mod queuestatus_tests;
#[cfg(test)]
mod msgwait_tests;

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
/// Height of the shell's taskbar along the bottom of the screen at 100 %:
/// the work area (SPI_GETWORKAREA, GetMonitorInfo, maximized windows) ends
/// above it. 48, Windows 11's own at 96 DPI (the windows-oracle's frame
/// probe measured SM_CYMAXIMIZED as 768 - 48 + 16 there, #896): a program
/// that fills the work area gets the room it gets on Windows (#1816).
pub const TASKBAR_HEIGHT: i32 = 48;

/// The taskbar's height on the screen: `TASKBAR_HEIGHT` at the shell's
/// scale (#23).
pub fn taskbar_height() -> i32 {
    crate::win32::dpi::scale(TASKBAR_HEIGHT, crate::win32::dpi::shell_dpi())
}

const CW_USEDEFAULT: i32 = i32::MIN;

pub fn lo(value: u32) -> i32 {
    value as u16 as i16 as i32
}

pub fn hi(value: u32) -> i32 {
    (value >> 16) as u16 as i16 as i32
}

/// TabbedTextOut's and GetTabbedTextExtent's tab stops: `count` of them
/// at `va`.
pub fn tab_stops(memory: &mut dyn GuestMemory, count: u32, va: u64) -> Vec<i32> {
    use crate::win32::GuestMemoryAt;
    (0..u64::from(count.min(64))).map(|i| memory.read_u32_at(va + i * 4).unwrap_or(0) as i32).collect()
}

/// How far apart the tab stops are when none are given: eight average
/// characters of the DC's font, the average being the dialog units'
/// (the 52 letters' width by 52, rounded), not tmAveCharWidth. Windows,
/// #890 (run 50469340782): DejaVu Sans 16 has a tmAveCharWidth of 8 and
/// letters 508 wide, and its tabs are 80 apart. A raster font with an
/// overhang measures the letters as GetTextExtentPoint does, the overhang
/// counted once, and halves their sum by 26 rounded ((sum / 26 + 1) / 2):
/// MS Sans Serif 26 italic's 646 and 12 are 13 apart, 104, where upright
/// they are 12 (hfont1255.c round ovh1486, run 51212092545, #1498).
pub fn tab_default(ctx: &ApiContext, hdc: u32) -> i32 {
    let overhang = crate::win32::gdi::dc_overhang(ctx, hdc);
    if overhang > 0 {
        let letters = crate::win32::gdi::text_extent(ctx, hdc, b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz").0 + overhang;
        return 8 * ((letters / 26 + 1) / 2).max(1);
    }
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

// DefWindowProc's WM_PRINT (#2217).
mod print_msg;
