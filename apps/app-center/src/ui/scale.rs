//! The screen's scale (#23). The App Center is DPI aware (system aware:
//! it asks with SetProcessDPIAware before its window) and lays everything
//! out in pixels at 96 DPI, as the rest of `ui` does; the painter and the
//! window multiply by the DPI Windows reports (GetDeviceCaps' LOGPIXELSY)
//! on the way out and divide on the way in, so text is drawn in fonts made
//! for the real size (sharp, not stretched) on Windows as on OTW.

use super::geom::Rect;

/// A DPI: 96 is 100 %, 144 is 150 %.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scale {
    pub dpi: i32,
}

impl Default for Scale {
    fn default() -> Self {
        Scale { dpi: 96 }
    }
}

impl Scale {
    /// From the DPI Windows reports; 100 % for none (0) or less.
    pub fn new(dpi: i32) -> Scale {
        Scale { dpi: dpi.max(96) }
    }

    /// `v` pixels at 96 DPI, on the screen: MulDiv(v, dpi, 96), a half
    /// away from 0, as Windows scales.
    pub fn px(self, v: i32) -> i32 {
        let p = i64::from(v) * i64::from(self.dpi);
        (if p >= 0 { (p + 48) / 96 } else { (p - 48) / 96 }) as i32
    }

    /// `v` screen pixels, at 96 DPI (the pointer, the client size).
    pub fn logical(self, v: i32) -> i32 {
        let p = i64::from(v) * 96;
        let half = i64::from(self.dpi / 2);
        (if p >= 0 { (p + half) / i64::from(self.dpi) } else { (p - half) / i64::from(self.dpi) }) as i32
    }

    /// A client area `v` screen pixels wide (or tall), at 96 DPI: the
    /// least size that, drawn at the screen's scale, covers all of it
    /// (`px(cover(v)) >= v`; rounding to the nearest left a column bare
    /// at 175 %).
    pub fn cover(self, v: i32) -> i32 {
        if v <= 0 {
            0
        } else {
            self.point(v - 1) + 1
        }
    }

    /// The pixel at 96 DPI that screen pixel `v` (a mouse point) lies
    /// in: the largest `l` with `px(l) <= v`, so a point is inside a
    /// rectangle exactly when it is inside that rectangle as painted
    /// ([`rect`](Self::rect)).
    pub fn point(self, v: i32) -> i32 {
        let mut l = (i64::from(v) * 96).div_euclid(i64::from(self.dpi)) as i32;
        while self.px(l + 1) <= v {
            l += 1;
        }
        while self.px(l) > v {
            l -= 1;
        }
        l
    }

    /// A rectangle at 96 DPI, on the screen: each edge scaled, so
    /// rectangles that touch still touch.
    pub fn rect(self, r: Rect) -> Rect {
        Rect::new(self.px(r.left), self.px(r.top), self.px(r.right), self.px(r.bottom))
    }

    /// The back buffer's size in screen pixels for a layout whose client
    /// area is `client` (at 96 DPI): what the painter draws into and the
    /// window copies out, not the 96-DPI size.
    pub fn back_buffer(self, client: Rect) -> (i32, i32) {
        let r = self.rect(client);
        (r.width(), r.height())
    }

    /// A line `width` pixels thick at 96 DPI: at least 1 on the screen.
    pub fn line(self, width: i32) -> i32 {
        self.px(width).max(1)
    }
}

#[cfg(test)]
#[path = "scale_tests.rs"]
mod tests;
