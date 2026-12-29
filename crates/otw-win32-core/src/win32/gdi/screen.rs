//! The screen DC (GetDC(0), CreateDC("DISPLAY")): what a read from it
//! sees and what is drawn on it.
//!
//! A read (BitBlt or StretchBlt from it, GetPixel) sees the screen as it
//! is shown (#919), only the part the call reads (#956): on bare metal
//! the desktop's copy of what is on the screen ([`shown_rows`], #957),
//! in the headless runner the program's own windows composed on the
//! desktop's colour ([`compose_area`]).
//!
//! What a program draws on it (a rubber band, an XOR drag rectangle, a
//! magnifier's frame) shows over the windows until what is under it
//! changes or the window under it repaints (BeginPaint), as on Windows,
//! where the drawing goes onto the screen and stays until a window paints
//! there (#955). A drawing call starts from
//! the screen as shown, so XOR drawn twice takes itself off; the pixels
//! it changed are its [`ScreenInk`], which the desktop (or the runner's
//! screenshot) puts over the screen it composes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Arc;

use crate::win32::{
    gfx::{Rect, Region, Surface},
    GuestWindow, SharedState,
};

/// The desktop's colour where no window is, in the headless runner.
pub const DESKTOP: u32 = 0x00_8080;

/// A pixel drawn on the screen DC: at `x` of its row, `ink` over a
/// screen that had `under` there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dot {
    x: u32,
    under: u32,
    ink: u32,
}

/// What a program drew on the screen DC, over the screen as it was:
/// each pixel with what was under it. A pixel shows while the screen
/// under it is still what it was drawn over; a window painting there
/// takes it away.
///
/// By rows, each shared (a copy, the desktop's, costs only the rows'
/// handles, and the program's next drawing copies only the rows it
/// changes).
#[derive(Clone, Debug, Default)]
pub struct ScreenInk {
    width: i32,
    height: i32,
    rows: Vec<Option<Arc<Vec<Dot>>>>,
    /// Changed each time the pixels change.
    serial: u64,
}

impl ScreenInk {
    /// Nothing drawn.
    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(Option::is_none)
    }

    /// A count that changes whenever the pixels do: the desktop copies
    /// them again then.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Whether the pixel at (`x`, `y`) of the screen is drawn.
    pub fn has(&self, x: i32, y: i32) -> bool {
        y >= 0 && x >= 0 && self.rows.get(y as usize).and_then(Option::as_ref).is_some_and(|row| row.iter().any(|d| d.x as i32 == x))
    }

    /// The box of the pixels drawn; None: none.
    pub fn bounds(&self) -> Option<Rect> {
        let mut found: Option<Rect> = None;
        for (y, row) in self.rows.iter().enumerate() {
            let Some(row) = row else { continue };
            let (Some(first), Some(last)) = (row.first(), row.last()) else { continue };
            let (y, left, right) = (y as i32, first.x as i32, last.x as i32 + 1);
            found = Some(match found {
                Some(r) => Rect::new(r.left.min(left), r.top, r.right.max(right), y + 1),
                None => Rect::new(left, y, right, y + 1),
            });
        }
        found
    }

    /// How many pixels are drawn.
    pub fn len(&self) -> usize {
        self.rows.iter().flatten().map(|row| row.len()).sum()
    }

    /// A drawing call on the screen DC found the screen `before` (as
    /// shown, with this ink over it) and left it `after`: the pixels it
    /// changed are drawn over what `before` had there (or over what an
    /// earlier drawing found, when it was over one that still shows). A
    /// pixel back to what was under it is no longer drawn (XOR twice); a
    /// pixel `before` does not show is gone (what is under it changed).
    pub fn record(&mut self, before: &Surface, after: &Surface) {
        if (before.width, before.height) != (after.width, after.height) || before.pixels.len() != after.pixels.len() {
            return;
        }
        if (self.width, self.height) != (before.width, before.height) {
            *self = ScreenInk { width: before.width, height: before.height, rows: vec![None; before.height.max(0) as usize], serial: self.serial.wrapping_add(1) };
        }
        let w = self.width.max(0) as usize;
        let mut changed = false;
        for (y, row) in self.rows.iter_mut().enumerate() {
            let (b, a) = (&before.pixels[y * w..][..w], &after.pixels[y * w..][..w]);
            if b == a && row.is_none() {
                continue;
            }
            // (Those `before` does not show: what is under them changed.)
            let mut dots: Vec<Dot> = row.as_deref().map(|dots| dots.iter().filter(|d| b[d.x as usize] == d.ink).copied().collect()).unwrap_or_default();
            if b != a {
                let mut merged = Vec::with_capacity(dots.len());
                let mut old = dots.into_iter().peekable();
                for x in 0..w {
                    if b[x] == a[x] {
                        continue;
                    }
                    while let Some(dot) = old.next_if(|d| (d.x as usize) < x) {
                        merged.push(dot);
                    }
                    let under = old.next_if(|d| d.x as usize == x).map_or(b[x], |d| d.under);
                    if a[x] != under {
                        merged.push(Dot { x: x as u32, under, ink: a[x] });
                    }
                }
                merged.extend(old);
                dots = merged;
            }
            let new = (!dots.is_empty()).then(|| Arc::new(dots));
            if new != *row {
                *row = new;
                changed = true;
            }
        }
        if changed {
            self.serial = self.serial.wrapping_add(1);
        }
    }

    /// No longer draw the pixels inside `region` (of the screen): a
    /// window repaints there (BeginPaint). Whether any were.
    pub fn forget(&mut self, region: &Region) -> bool {
        let mut gone = false;
        for rect in &region.rects {
            let rect = rect.intersect(&Rect::new(0, 0, self.width, self.height));
            for y in rect.top.max(0)..rect.bottom {
                let Some(row) = &mut self.rows[y as usize] else { continue };
                let inside = |d: &Dot| (rect.left..rect.right).contains(&(d.x as i32));
                if row.iter().any(inside) {
                    Arc::make_mut(row).retain(|d| !inside(d));
                    gone = true;
                    if row.is_empty() {
                        self.rows[y as usize] = None;
                    }
                }
            }
        }
        if gone {
            self.serial = self.serial.wrapping_add(1);
        }
        gone
    }

    /// Put the pixels inside `area` over `frame` (the screen, of the size
    /// they were drawn on) where it still has what they were drawn over.
    pub fn show(&self, frame: &mut Surface, area: Rect) {
        if (frame.width, frame.height) != (self.width, self.height) {
            return;
        }
        let area = area.intersect(&frame.bounds());
        if area.is_empty() {
            return;
        }
        let w = self.width as usize;
        for y in area.top..area.bottom {
            let Some(row) = &self.rows[y as usize] else { continue };
            let pixels = &mut frame.pixels[y as usize * w..][..w];
            for dot in row.iter().filter(|d| (area.left..area.right).contains(&(d.x as i32))) {
                let pixel = &mut pixels[dot.x as usize];
                if *pixel & 0xFF_FFFF == dot.under {
                    *pixel = dot.ink;
                }
            }
        }
    }
}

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

/// Whether `window` shows on the desktop as a window of its own.
pub fn on_the_desktop(window: &GuestWindow) -> bool {
    const WS_CHILD: u32 = 0x4000_0000;
    (window.parent == 0 || window.style & WS_CHILD == 0) && window.visible && !window.minimized
}

/// The part of `window` (in its own coordinates) captures of the screen
/// show black: with a display affinity (WDA_MONITOR and
/// WDA_EXCLUDEFROMCAPTURE, any value with bit 0 set; 0x10 hides nothing,
/// `dda2754`), all inside the frame's line that shows, or all of a window
/// without a wide frame (Windows Server 2025; `wda2042`).
pub fn masked_part(window: &GuestWindow) -> Option<Rect> {
    if window.display_affinity & 1 == 0 {
        return None;
    }
    let shown = crate::win32::user::shown_bounds(window);
    let line = crate::win32::user::wide_frame(window.style) as i32;
    Some(Rect::new(shown.left + line, shown.top + line, shown.right - line, shown.bottom - line))
}

/// `area` of the screen as the headless runner shows it into `screen`
/// (the screen's size): the program's top-level windows, back to front,
/// on the desktop's colour, and what it drew on the screen DC over them.
/// Only `area` is composed: a colour picker's GetPixel composes one pixel
/// (#956). `capture`: the program reads the screen (BitBlt or GetPixel
/// of the screen DC, desktop duplication), which shows a window with a
/// display affinity black ([`masked_part`]), under the windows above it
/// (#2042).
pub fn compose_area(shared: &SharedState, area: Rect, screen: &mut Surface, capture: bool) {
    let area = area.intersect(&screen.bounds());
    if area.is_empty() {
        return;
    }
    let mut part = Surface::new(area.right - area.left, area.bottom - area.top, 24);
    part.pixels.fill(DESKTOP);
    for window in &shared.gui.windows {
        if !on_the_desktop(window) {
            continue;
        }
        super::compose_window(shared, window.hwnd, &mut part, window.x - area.left, window.y - area.top, false);
        if let Some(inside) = masked_part(window).filter(|_| capture) {
            let inside = inside.offset(window.x - area.left, window.y - area.top).intersect(&part.bounds());
            let width = part.width as usize;
            for y in (inside.top..inside.bottom).filter(|_| !inside.is_empty()) {
                part.pixels[y as usize * width..][inside.left as usize..inside.right as usize].fill(0);
            }
        }
    }
    let (w, n) = (screen.width as usize, part.width as usize);
    for (y, row) in (area.top..area.bottom).zip(part.pixels.chunks_exact(n.max(1))) {
        screen.pixels[y as usize * w + area.left as usize..][..n].copy_from_slice(row);
    }
    shared.gdi.ink.show(screen, area);
}

#[cfg(test)]
mod tests;
