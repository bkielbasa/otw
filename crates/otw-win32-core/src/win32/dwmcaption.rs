//! The caption buttons the DWM draws and hit-tests itself (#2004).
//!
//! A window that takes its caption's area into its client area
//! (WM_NCCALCSIZE) and extends the DWM frame over it
//! (DwmExtendFrameIntoClientArea) still gets its minimize, maximize and
//! close buttons: the DWM draws them over the glass, and
//! `DwmDefWindowProc` answers WM_NCHITTEST over them, which the program
//! passes on (SumatraPDF's tabs in the title bar). Where they are is not
//! where DefWindowProc's own hit test puts a standard caption's buttons
//! (`user::caption_buttons`): windows-oracle probe `dwm2004.c`, Windows
//! Server 2025 and 2022 at 100 %, the same on both.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::{Rect, Region, Surface};
use crate::win32::see_through::Glass;
use crate::win32::user::{HTCLOSE, HTMAXBUTTON, HTMINBUTTON, WS_CAPTION, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU};
use crate::win32::GuestWindow;

/// DWMWA_CAPTION_BUTTON_BOUNDS.
pub const DWMWA_CAPTION_BUTTON_BOUNDS: u32 = 5;
/// DWMWA_EXTENDED_FRAME_BOUNDS.
pub const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;

/// The rectangle DwmGetWindowAttribute answers for `attribute` (one of
/// the two above) of `hwnd`: Err for a window that is not top-level
/// (none, a child, the desktop: E_HANDLE, wda2042.c); Ok(None) for the
/// caption buttons of another process's window (not known here).
pub fn rect_attribute(ctx: &crate::win32::ApiContext, hwnd: u32, attribute: u32) -> Result<Option<Rect>, ()> {
    use crate::win32::user::WS_CHILD;
    {
        let shared = ctx.shared.borrow();
        if let Some(w) = shared.gui.window(hwnd) {
            if w.parent != 0 && w.style & WS_CHILD != 0 {
                return Err(());
            }
            return Ok(Some(if attribute == DWMWA_CAPTION_BUTTON_BOUNDS { buttons(w).bounds } else { crate::win32::user::extended_frame_bounds(&shared.gui, w) }));
        }
    }
    crate::win32::xmsg::other_process(ctx, hwnd).ok_or(())?;
    match crate::win32::embed::geometry_of(hwnd) {
        Some(g) if g.child => Err(()),
        Some(g) if attribute == DWMWA_EXTENDED_FRAME_BOUNDS => Ok(Some(Rect::new(g.frame.0, g.frame.1, g.frame.2, g.frame.3))),
        _ => Ok(None),
    }
}

/// The DWM's caption buttons of a window, in its coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buttons {
    /// What DwmGetWindowAttribute(DWMWA_CAPTION_BUTTON_BOUNDS) answers:
    /// from the left of the leftmost button (a few pixels more) to the
    /// right of the close button, rows 0 to 30; empty at the right
    /// without a system menu.
    pub bounds: Rect,
    pub close: Option<Rect>,
    pub maximize: Option<Rect>,
    pub minimize: Option<Rect>,
    /// The window is maximized: the maximize button shows the restore
    /// glyph.
    pub maximized: bool,
}

/// Where the DWM has `window`'s caption buttons (run 51677756998; right
/// edges exclusive):
///
/// - not maximized, the window `w` wide: the close button from w - 54 to
///   w - 7, the maximize button from w - 100, the minimize button from
///   w - 147, rows 1 to 30; the bounds from w - 153 to w - 7, rows 0 to
///   29 (bottom 30); the same with one box only, a fixed frame, or a
///   sheet of glass;
/// - a system menu and neither box: the close button alone, from w - 41
///   to w - 7, the bounds from w - 56;
/// - a tool window: its close button from w - 29 to w - 8, rows 0 to 20,
///   the bounds from w - 56;
/// - without a system menu: no buttons, the bounds empty at w - 7;
///   without a caption at w - 6, 29 high;
/// - maximized (the window 8 off the screen on each side): the close
///   button from w - 56 to w - 8, the maximize button from w - 102, the
///   minimize button from w - 149, rows 8 to 36; the bounds from w - 155
///   to w - 9, rows 0 to 29; alone, the close button from w - 43, the
///   bounds from w - 58.
pub fn buttons(window: &GuestWindow) -> Buttons {
    let w = window.width;
    let maximized = window.maximized;
    let none = Buttons { bounds: Rect::new(w - 7, 0, w - 7, 30), close: None, maximize: None, minimize: None, maximized };
    if window.style & WS_CAPTION != WS_CAPTION {
        // (Measured of a WS_POPUP | WS_SYSMENU | WS_THICKFRAME window.)
        return Buttons { bounds: Rect::new(w - 6, 0, w - 6, 29), ..none };
    }
    if window.style & WS_SYSMENU == 0 {
        return none;
    }
    // One box is both buttons, the other one disabled.
    let boxes = window.style & (WS_MINIMIZEBOX | WS_MAXIMIZEBOX) != 0;
    if window.ex_style & WS_EX_TOOLWINDOW != 0 {
        // A tool window's small close button, rows 0 to 20 (its boxes
        // shown by none). (A maximized one is taken to be the same: not
        // measured.)
        return Buttons { bounds: Rect::new(w - 56, 0, w - 7, 30), close: Some(Rect::new(w - 29, 0, w - 8, 21)), ..none };
    }
    if maximized {
        let (top, bottom) = (8, 37);
        let close = Rect::new(w - 56, top, w - 8, bottom);
        if !boxes {
            return Buttons { bounds: Rect::new(w - 58, 0, w - 9, 30), close: Some(Rect::new(w - 43, top, w - 8, bottom)), ..none };
        }
        return Buttons {
            bounds: Rect::new(w - 155, 0, w - 9, 30),
            close: Some(close),
            maximize: Some(Rect::new(w - 102, top, w - 56, bottom)),
            minimize: Some(Rect::new(w - 149, top, w - 102, bottom)),
            maximized,
        };
    }
    let (top, bottom) = (1, 31);
    if !boxes {
        return Buttons { bounds: Rect::new(w - 56, 0, w - 7, 30), close: Some(Rect::new(w - 41, top, w - 7, bottom)), ..none };
    }
    Buttons {
        bounds: Rect::new(w - 153, 0, w - 7, 30),
        close: Some(Rect::new(w - 54, top, w - 7, bottom)),
        maximize: Some(Rect::new(w - 100, top, w - 54, bottom)),
        minimize: Some(Rect::new(w - 147, top, w - 100, bottom)),
        maximized,
    }
}

/// The part of `window` (its coordinates) its DWM frame does not reach:
/// for positive margins the client area less its bands, a side with no
/// band reaching across the frame to the window's edge (glass 16 rows
/// high takes the close button's columns over the frame at its right in
/// its rows only, dwm2004.c); None for a sheet of glass or none.
fn opaque_part(window: &GuestWindow) -> Option<Rect> {
    let Some(Glass::Margins { left, right, top, bottom }) = window.glass else { return None };
    let (l, t, r, b) = crate::win32::user::nc_insets(window);
    let client = Rect::new(l, t, window.width - r, window.height - b);
    let edge = |band: i32, inner: i32, outer: i32| if band > 0 { inner } else { outer };
    Some(Rect::new(
        edge(left, client.left + left, 0),
        edge(top, client.top + top, 0),
        edge(right, client.right - right, window.width),
        edge(bottom, client.bottom - bottom, window.height),
    ))
}

/// Whether (x, y), in `window`'s coordinates, is where its DWM frame is
/// extended to (none without DwmExtendFrameIntoClientArea). A window
/// whose client area does not start above its caption's bottom keeps its
/// standard caption (OTW's frame draws and hit-tests its buttons): never
/// on the DWM's glass for them.
pub fn on_glass(window: &GuestWindow, x: i32, y: i32) -> bool {
    if window.glass.is_none() || !Rect::new(0, 0, window.width, window.height).contains(x, y) {
        return false;
    }
    if crate::win32::user::nc_insets(window).1 >= buttons(window).bounds.bottom {
        return false;
    }
    !opaque_part(window).is_some_and(|r| r.contains(x, y))
}

/// What DwmDefWindowProc's WM_NCHITTEST answers at (x, y) of `window`:
/// the button there where the window's glass is (none where its client
/// area covers the buttons opaquely, nor over a standard caption, whose
/// buttons DefWindowProc finds).
pub fn hit(window: &GuestWindow, x: i32, y: i32) -> Option<i32> {
    // (The row under a top band of glass hits too: glass 16 rows high,
    // rows 0 to 15, hits in rows 1 to 16, dwm2004.c.)
    if !on_glass(window, x, y) && !(y > 0 && on_glass(window, x, y - 1)) {
        return None;
    }
    let b = buttons(window);
    [(b.close, HTCLOSE), (b.maximize, HTMAXBUTTON), (b.minimize, HTMINBUTTON)]
        .into_iter()
        .find_map(|(rect, hit)| rect.filter(|r| r.contains(x, y)).map(|_| hit))
}

/// The DWM's buttons `window` shows over its glass: the glyphs to draw
/// (`theme::GLYPH_*`) and where, clipped to the glass by the caller.
/// None when its glass reaches none of them: no glyph, that is. A band of
/// one pixel round the client area, as frameless programs ask for to have
/// a shadow, shows none (Audacity maximized, #3020).
pub fn shown(window: &GuestWindow) -> Option<Vec<(Rect, u8)>> {
    window.glass?;
    /// From a button's middle to the top of its glyph, 10 pixels high.
    const GLYPH: i32 = 5;
    let b = buttons(window);
    let maximize = if b.maximized { crate::win32::theme::GLYPH_RESTORE } else { crate::win32::theme::GLYPH_MAXIMIZE };
    let list: Vec<(Rect, u8)> = [(b.minimize, crate::win32::theme::GLYPH_MINIMIZE), (b.maximize, maximize), (b.close, crate::win32::theme::GLYPH_CLOSE)]
        .into_iter()
        .filter_map(|(rect, glyph)| rect.map(|r| (r, glyph)))
        .filter(|(r, _)| on_glass(window, r.left + r.width() / 2, r.top + r.height() / 2 - GLYPH))
        .collect();
    (!list.is_empty()).then_some(list)
}

/// The caption buttons a click on `window`'s caption button tracks
/// (close, maximize, minimize): the DWM's where its glass shows them,
/// else DefWindowProc's own (`user::caption_buttons`).
pub fn pressed_buttons(window: &GuestWindow) -> (Option<Rect>, Option<Rect>, Option<Rect>) {
    if shown(window).is_some() {
        let b = buttons(window);
        return (b.close, b.maximize, b.minimize);
    }
    crate::win32::user::caption_buttons(window)
}

/// The DWM's buttons of a top-level window as the desktop composes them
/// over its glass (`gdi::WindowShot`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shot {
    /// The buttons (window coordinates) and their glyphs.
    pub buttons: Vec<(Rect, u8)>,
    /// The window's glass, in its coordinates: what of them shows.
    pub glass: Region,
    /// Drawn as an active window's caption.
    pub active: bool,
}

/// [`Shot`] of `window` (None: no button on its glass).
pub fn shoot(window: &GuestWindow, active: bool) -> Option<Shot> {
    let buttons = shown(window)?;
    let mut glass = Region::from_rect(Rect::new(0, 0, window.width, window.height));
    if let Some(opaque) = opaque_part(window) {
        glass = glass.subtract_rect(&opaque);
    }
    Some(Shot { buttons, glass, active })
}

impl Shot {
    /// Draw them on `frame`, the window being at (`x`, `y`) of it, over
    /// what its glass shows there (the DWM draws them over the program's
    /// pixels).
    pub fn draw_on(&self, frame: &mut Surface, x: i32, y: i32) {
        self.draw_within(frame, x, y, &Region::from_rect(frame.bounds()));
    }

    /// [`draw_on`](Self::draw_on) only inside `within` (of `frame`).
    pub fn draw_within(&self, frame: &mut Surface, x: i32, y: i32, within: &Region) {
        let mut clip = self.glass.clone();
        clip.offset(x, y);
        let clip = clip.intersect(within).intersect_rect(&frame.bounds());
        if clip.is_empty() {
            return;
        }
        let mut p = crate::win32::user::Painter { surface: frame, clip, ox: x, oy: y, mirror: None, zoom: Default::default() };
        for &(rect, glyph) in &self.buttons {
            crate::win32::theme::caption_button(&mut p, rect, glyph, self.active, false);
        }
    }
}

#[cfg(test)]
#[path = "dwmcaption_tests.rs"]
mod tests;
