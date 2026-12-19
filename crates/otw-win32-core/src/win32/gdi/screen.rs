//! The screen DC (GetDC(0), CreateDC("DISPLAY")): what a read from it
//! sees.
//!
//! A read (BitBlt or StretchBlt from it, GetPixel) sees the screen as it
//! is shown (#919), only the part the call reads (#956): on bare metal
//! the desktop's copy of what is on the screen ([`shown_rows`], #957),
//! in the headless runner the program's own windows composed on the
//! desktop's colour ([`compose_area`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gfx::{Rect, Surface},
    SharedState,
};

/// The desktop's colour where no window is, in the headless runner.
pub const DESKTOP: u32 = 0x00_8080;

/// The rows `rows` of the screen as the desktop shows it (`width` by
/// `height`, `pixels` as the framebuffer has them: 0x00RRGGBB on a BGR
/// screen, 0x00BBGGRR on an RGB one) into `surface`, made the screen's
/// size first, as 0x00RRGGBB (#957). A pixel with its top byte set (none
/// shown there yet) reads black.
pub fn shown_rows(surface: &mut Surface, rows: core::ops::Range<i32>, (width, height): (usize, usize), bgr: bool, pixels: &[u32]) {
    let (w, h) = (width as i32, height as i32);
    if (surface.width, surface.height, surface.bits_per_pixel) != (w, h, 24) {
        *surface = Surface::new(w, h, 24);
    }
    if pixels.len() < width * height || surface.pixels.len() < width * height {
        return;
    }
    let from = rows.start.clamp(0, h) as usize * width;
    let to = (rows.end.clamp(0, h) as usize * width).max(from);
    for (target, &p) in surface.pixels[from..to].iter_mut().zip(&pixels[from..to]) {
        *target = if bgr { p & 0xFF_FFFF } else { (p & 0xFF) << 16 | (p & 0xFF00) | (p >> 16 & 0xFF) };
    }
}

/// `area` of the screen as the headless runner shows it into `screen`
/// (the screen's size): the program's top-level windows, back to front,
/// on the desktop's colour.
/// Only `area` is composed: a colour picker's GetPixel composes one pixel
/// (#956).
pub fn compose_area(shared: &SharedState, area: Rect, screen: &mut Surface) {
    const WS_CHILD: u32 = 0x4000_0000;
    let area = area.intersect(&screen.bounds());
    if area.is_empty() {
        return;
    }
    let mut part = Surface::new(area.right - area.left, area.bottom - area.top, 24);
    part.pixels.fill(DESKTOP);
    for window in &shared.gui.windows {
        if !(window.parent == 0 || window.style & WS_CHILD == 0) || !window.visible || window.minimized {
            continue;
        }
        super::compose_window(shared, window.hwnd, &mut part, window.x - area.left, window.y - area.top, false);
    }
    let (w, n) = (screen.width as usize, part.width as usize);
    for (y, row) in (area.top..area.bottom).zip(part.pixels.chunks_exact(n.max(1))) {
        screen.pixels[y as usize * w + area.left as usize..][..n].copy_from_slice(row);
    }
}

#[cfg(test)]
mod tests;
