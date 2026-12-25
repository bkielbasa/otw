//! Which colours a program's scroll bars are drawn in, and DefWindowProc's
//! answer to WM_CTLCOLORSCROLLBAR (#2252, #2245).
//!
//! Measured on Windows Server 2025 (`scripts/windows-oracle/scroll2252.c`,
//! run 51857731710, x86 and x64, with a comctl32 6 manifest and without):
//!
//! * A window's own bars (WS_HSCROLL, WS_VSCROLL: a plain window's, a
//!   list view's with only a horizontal bar, only a vertical one or both,
//!   a list box's, an edit's, a tree view's, a top-level window's) and a
//!   themed SCROLLBAR control are light (the track f0f0f0, the thumb
//!   858585, the box between two bars f0f0f0), whatever the program's
//!   comctl32 is.
//! * They are dark (track 171717, thumb 959595, the box 383838) for a
//!   window given `SetWindowTheme(hwnd, L"DarkMode_Explorer", NULL)`
//!   (itself: a list view's own bars, a SCROLLBAR control), and for one
//!   given `AllowDarkModeForWindow(hwnd, TRUE)` and
//!   `SetWindowTheme(hwnd, L"Explorer", NULL)` while
//!   ShouldAppsUseDarkMode answers yes. Not for either of the two alone,
//!   not for SetPreferredAppMode(ForceDark) alone, and not for
//!   `DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)`, which is the
//!   title bar's.
//! * Only a SCROLLBAR control asks its parent WM_CTLCOLORSCROLLBAR (a
//!   window's own bars ask nobody); a brush the parent answers fills the
//!   track beside the thumb, themed or not.
//! * DefWindowProc (A and W, any control or none) answers
//!   WM_CTLCOLORSCROLLBAR with a pattern brush (GetObject: BS_PATTERN,
//!   colour 0), not a system brush, and sets the DC's text colour to
//!   COLOR_3DFACE and its background colour to COLOR_3DHILIGHT (told
//!   apart by SetSysColors; COLOR_SCROLLBAR and COLOR_WINDOW change
//!   nothing); the background mode and the brush origin stay. The brush
//!   fills a checkerboard of the two, the text colour at 0,0.
//!
//! OTW draws the bars in its own flat look; what it takes from Windows is
//! which of its two palettes a window's bars have: the light one, as a
//! program's window and button faces are light whatever the shell's look
//! is, unless the window asked for dark bars as above.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::theme::{self, Palette};
use crate::win32::uxtheme::{self, look::Class, Theme};
use crate::win32::SharedState;

/// The sub-application OTW's own dark windows give themselves (the
/// console's window): the one a program asks for dark bars with.
pub const DARK_BARS: &str = "DarkMode_Explorer";

/// Whether window `hwnd` asked for dark scroll bars: its
/// `SetWindowTheme` sub-application has a dark SCROLLBAR class in
/// Windows' style (`DarkMode_Explorer`), or it is `Explorer`, the window
/// was allowed dark mode (`AllowDarkModeForWindow`) and programs are to
/// use it (`ShouldAppsUseDarkMode`).
pub fn dark(shared: &SharedState, hwnd: u32) -> bool {
    let state = &shared.uxtheme;
    let Some((Some(app), _)) = state.window_names.get(&hwnd) else {
        return false;
    };
    let app = app.trim();
    if app.eq_ignore_ascii_case("Explorer") {
        return state.dark_windows.contains(&hwnd) && uxtheme::should_apps_use_dark_mode(state.app_mode, uxtheme::user_wants_dark_in(shared, "AppsUseLightTheme"));
    }
    // (SBP_LOWERTRACKVERT: the track.)
    Theme::variant(app, Class::ScrollBar).is_some_and(|theme| theme.dark(6, 1))
}

/// The palette window `hwnd`'s scroll bars are drawn with.
pub fn of(shared: &SharedState, hwnd: u32) -> &'static Palette {
    theme::bars(dark(shared, hwnd))
}

/// A scroll bar in `look`'s colours: [`draw_scroll_bar_arrows`] for a
/// program's window.
#[allow(clippy::too_many_arguments)]
pub fn draw(p: &mut Painter<'_>, look: &Palette, rect: Rect, vertical: bool, arrow: i32, (min, max, pos, page): (i32, i32, i32, u32), disabled: u8) {
    let length = if vertical { rect.height() } else { rect.width() };
    let arrow_size = arrow.min(length / 2);
    let disabled = if scroll_range_empty(min, max, page) { ESB_DISABLE_BOTH } else { disabled & ESB_DISABLE_BOTH };
    theme::scroll_bar(
        p,
        look,
        rect,
        vertical,
        arrow_size,
        if disabled == ESB_DISABLE_BOTH { None } else { scroll_thumb(length, arrow, min, max, pos, page) },
        (disabled & 1 == 0, disabled & 2 == 0),
    );
}

/// The track of a bar `length` long beside its thumb: the stretches
/// before and after it between the arrows (along the bar), which a
/// SCROLLBAR control fills with the brush its parent answered
/// WM_CTLCOLORSCROLLBAR with.
pub fn track_beside_thumb(length: i32, arrow: i32, (min, max, pos, page): (i32, i32, i32, u32), disabled: u8) -> [(i32, i32); 2] {
    let arrow_size = arrow.min(length / 2);
    let whole = (arrow_size, length - arrow_size);
    let thumb = if scroll_range_empty(min, max, page) || disabled & ESB_DISABLE_BOTH == ESB_DISABLE_BOTH { None } else { scroll_thumb(length, arrow, min, max, pos, page) };
    match thumb {
        Some((start, size)) => [(whole.0, start), (start + size, whole.1)],
        None => [whole, (whole.1, whole.1)],
    }
}

/// The process's brush DefWindowProc answers WM_CTLCOLORSCROLLBAR with
/// (made once, kept): a pattern brush of a one-bit checkerboard, whose
/// 0 bits (0,0 is one) a DC draws in its text colour and whose 1 bits in
/// its background colour.
fn checkerboard(ctx: &ApiContext) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let kept = shared.gui.scroll_bar_brush;
    if kept != 0 && shared.gdi.objects.contains_key(&kept) {
        return kept;
    }
    let mut surface = gfx::Surface::new(8, 8, 1);
    for (at, pixel) in surface.pixels.iter_mut().enumerate() {
        *pixel = if (at % 8 + at / 8) % 2 == 1 { 0xFF_FFFF } else { 0 };
    }
    let handle = shared.gdi.insert(gdi::GdiObject::Brush(gdi::Brush::Pattern(surface)));
    shared.gui.scroll_bar_brush = handle;
    handle
}

/// DefWindowProc's WM_CTLCOLORSCROLLBAR: the checkerboard brush, the
/// DC's text colour COLOR_3DFACE and its background colour
/// COLOR_3DHILIGHT; its background mode and brush origin as they were.
pub fn ctl_color_scroll_bar(ctx: &ApiContext, hdc: u32) -> u32 {
    let brush = checkerboard(ctx);
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.text_color = gfx::rgb_to_colorref(sys_color(15));
        dc.attrs.bk_color = gfx::rgb_to_colorref(sys_color(20));
    }
    brush
}

/// Whether `brush` is one a SCROLLBAR control's parent chose itself: not
/// none, and not DefWindowProc's.
pub fn own_brush(ctx: &ApiContext, brush: u32) -> bool {
    brush != 0 && brush != ctx.shared.borrow().gui.scroll_bar_brush
}

// (Tests: `controls/bar_colour_tests.rs`, with the SCROLLBAR control's.)
