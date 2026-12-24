//! A painter's zoom (#1802): a window laid out at 100 % drawn at the
//! screen's scale. The window keeps its sizes in 100 % pixels ("logical"),
//! a [`Zoom`] maps them onto the screen: its logical area onto the
//! physical one, edge to edge, and its text in the face `percent` larger,
//! drawn at that size (not a stretched bitmap). Pointer positions come
//! back the other way ([`Zoom::unmap_x`]): the pixel a control's last
//! drawn pixel is on finds that control.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::{self, FontFace, Rect};

/// Logical `from` is drawn at physical `to`; one logical pixel is
/// `x.0 / x.1` physical ones across, `y.0 / y.1` down; text and radii are
/// `percent` of their size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zoom {
    pub from: (i32, i32),
    pub to: (i32, i32),
    pub x: (i32, i32),
    pub y: (i32, i32),
    pub percent: i32,
}

impl Default for Zoom {
    fn default() -> Self {
        Self::NONE
    }
}

/// `n / d` rounded to the nearest (halves up), for any sign of `n`.
fn div_round(n: i64, d: i64) -> i32 {
    (2 * n + d).div_euclid(2 * d) as i32
}

impl Zoom {
    /// No zoom: everything where it is.
    pub const NONE: Zoom = Zoom { from: (0, 0), to: (0, 0), x: (1, 1), y: (1, 1), percent: 100 };

    /// `logical` drawn over `physical`, text at `percent`. An empty
    /// logical side maps as 1:1.
    pub fn new(logical: Rect, physical: Rect, percent: i32) -> Zoom {
        if logical == physical && percent == 100 {
            return Self::NONE;
        }
        let axis = |p: i32, l: i32| if l > 0 && p > 0 { (p, l) } else { (1, 1) };
        Zoom {
            from: (logical.left, logical.top),
            to: (physical.left, physical.top),
            x: axis(physical.width(), logical.width()),
            y: axis(physical.height(), logical.height()),
            percent: percent.max(1),
        }
    }

    pub fn active(&self) -> bool {
        *self != Self::NONE
    }

    pub fn map_x(&self, x: i32) -> i32 {
        self.to.0 + div_round(i64::from(x - self.from.0) * i64::from(self.x.0), i64::from(self.x.1))
    }

    pub fn map_y(&self, y: i32) -> i32 {
        self.to.1 + div_round(i64::from(y - self.from.1) * i64::from(self.y.0), i64::from(self.y.1))
    }

    /// A logical rectangle on the screen: its edges mapped (so rectangles
    /// that touch still touch).
    pub fn rect(&self, r: Rect) -> Rect {
        if !self.active() {
            return r;
        }
        Rect::new(self.map_x(r.left), self.map_y(r.top), self.map_x(r.right), self.map_y(r.bottom))
    }

    /// The logical column physical `px` is in: the last one drawn at or
    /// before it.
    pub fn unmap_x(&self, px: i32) -> i32 {
        Self::unmap_axis(px, self.from.0, self.to.0, self.x, |x| self.map_x(x))
    }

    pub fn unmap_y(&self, py: i32) -> i32 {
        Self::unmap_axis(py, self.from.1, self.to.1, self.y, |y| self.map_y(y))
    }

    fn unmap_axis(p: i32, from: i32, to: i32, (num, den): (i32, i32), map: impl Fn(i32) -> i32) -> i32 {
        let mut at = from + (i64::from(p - to) * i64::from(den)).div_euclid(i64::from(num)) as i32;
        while map(at + 1) <= p {
            at += 1;
        }
        while map(at) > p {
            at -= 1;
        }
        at
    }

    /// A physical point back in logical pixels.
    pub fn unmap(&self, (x, y): (i32, i32)) -> (i32, i32) {
        if !self.active() {
            return (x, y);
        }
        (self.unmap_x(x), self.unmap_y(y))
    }

    /// A size (text, a radius, an icon) at the zoom's percent.
    pub fn size(&self, n: i32) -> i32 {
        div_round(i64::from(n) * i64::from(self.percent), 100)
    }

    /// A physical width back in logical pixels (across).
    pub fn width_back(&self, w: i32) -> i32 {
        div_round(i64::from(w) * i64::from(self.x.1), i64::from(self.x.0))
    }

    /// The face text in `face` is drawn in: the one `percent` larger; none
    /// for the System and fixed faces, which stay as they are.
    pub fn face(&self, face: &FontFace) -> Option<&'static FontFace> {
        if self.percent == 100 || face.system || face.heavy {
            return None;
        }
        Some(gfx::pick_face(self.size(face.height), face.bold))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn none_leaves_everything_where_it_is() {
        let z = Zoom::NONE;
        assert!(!z.active());
        assert_eq!(z.rect(Rect::new(3, 4, 50, 60)), Rect::new(3, 4, 50, 60));
        assert_eq!(z.unmap((7, 9)), (7, 9));
        assert_eq!(z.size(13), 13);
    }

    #[test]
    fn a_logical_area_maps_edge_to_edge_and_back_to_the_last_pixel() {
        for (percent, w, h) in [(125, 1000, 700), (150, 1230, 615), (175, 1401, 877)] {
            let physical = Rect::sized(40, 30, w, h);
            let logical = Rect::sized(40, 30, w * 100 / percent, h * 100 / percent);
            let z = Zoom::new(logical, physical, percent);
            assert_eq!(z.rect(logical), physical);
            for x in logical.left..logical.right {
                let cell = z.rect(Rect::sized(x, logical.top, 1, 1));
                assert!(cell.width() >= 1, "{x} drawn");
                assert_eq!(z.unmap_x(cell.left), x);
                assert_eq!(z.unmap_x(cell.right - 1), x, "the last pixel of {x} at {percent} %");
            }
            for y in logical.top..logical.bottom {
                let cell = z.rect(Rect::sized(logical.left, y, 1, 1));
                assert_eq!(z.unmap_y(cell.bottom - 1), y);
            }
            assert_eq!(z.size(13), (13 * percent + 50) / 100);
        }
    }

    fn painter(surface: &mut gfx::Surface) -> crate::win32::user::Painter<'_> {
        let clip = gfx::Region::from_rect(surface.bounds());
        crate::win32::user::Painter { surface, clip, ox: 0, oy: 0, mirror: None, zoom: Zoom::NONE }
    }

    #[test]
    fn zoomed_text_is_drawn_in_the_larger_face_and_measured_back_at_100() {
        let mut surface = gfx::Surface::new(400, 60, 24);
        let z = Zoom::new(Rect::sized(0, 0, 320, 48), Rect::sized(0, 0, 400, 60), 125);
        assert_eq!(z.face(gfx::pick_face(13, false)).map(|f| f.height), Some(gfx::pick_face(16, false).height));
        let w = painter(&mut surface).zoomed(z, |p| p.text(8, 4, b"Settings", 0xFFFFFF, false));
        let big = gfx::pick_face(16, false).text_width(b"Settings");
        assert_eq!(w, z.width_back(big));
        // Drawn from where 8 is on the screen, as wide as the larger face.
        let lit: Vec<i32> = (0..400).filter(|&x| (0..60).any(|y| surface.get(x, y) == Some(0xFFFFFF))).collect();
        assert!(lit[0] >= z.map_x(8) && *lit.last().unwrap() < z.map_x(8) + big, "{lit:?}");
        assert!(*lit.last().unwrap() >= 8 + gfx::pick_face(13, false).text_width(b"Settings"), "larger than at 100 %");
    }

    #[test]
    fn a_zoomed_box_has_a_border_one_screen_pixel_wide() {
        let mut surface = gfx::Surface::new(200, 100, 24);
        let z = Zoom::new(Rect::sized(0, 0, 160, 80), Rect::sized(0, 0, 200, 100), 125);
        painter(&mut surface).zoomed(z, |p| crate::win32::theme::rounded_box(p, Rect::new(3, 3, 101, 41), 4, 0x00FF00, 0xFF0000));
        let (left, right, mid) = (z.map_x(3), z.map_x(101), z.map_y(22));
        assert_eq!(surface.get(left, mid), Some(0xFF0000));
        assert_eq!(surface.get(left + 1, mid), Some(0x00FF00));
        assert_eq!(surface.get(right - 1, mid), Some(0xFF0000));
        assert_eq!(surface.get(right - 2, mid), Some(0x00FF00));
        assert_eq!(surface.get(right, mid), Some(0));
    }
}
