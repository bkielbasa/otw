//! The screen DC (GetDC(0), CreateDC("DISPLAY")): what a read from it
//! sees.
//!
//! A read (BitBlt or StretchBlt from it, GetPixel) sees the screen as it
//! is shown (#919): on bare metal the desktop's copy of what is on the
//! screen ([`shown_rows`], #957), in the headless runner the program's own
//! windows composed on the desktop's colour.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::Surface;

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

#[cfg(test)]
mod tests;
