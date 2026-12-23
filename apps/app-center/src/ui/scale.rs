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

    /// A rectangle at 96 DPI, on the screen: each edge scaled, so
    /// rectangles that touch still touch.
    pub fn rect(self, r: Rect) -> Rect {
        Rect::new(self.px(r.left), self.px(r.top), self.px(r.right), self.px(r.bottom))
    }

    /// A line `width` pixels thick at 96 DPI: at least 1 on the screen.
    pub fn line(self, width: i32) -> i32 {
        self.px(width).max(1)
    }
}

#[cfg(test)]
#[path = "scale_tests.rs"]
mod tests;
