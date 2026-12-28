//! TrueType fonts turned or sheared on the device (#1374).
//!
//! Measured on Windows: scripts/windows-oracle/hfont1254.c round 1374
//! (DejaVu Sans, Liberation Sans, Carlito, Caladea and Selawik under world
//! transforms that turn by 30, 45, 90, 180, 270 and 330 degrees, alone and
//! with scales of 2 by 3 and 2 by 1 before and after the turn, shears, and
//! escapements of 90 and 30 degrees in GM_COMPATIBLE and GM_ADVANCED; kept
//! as `gdi/testdata/hfont1374-windows.txt`, replayed by
//! `gdi/truetype_turned_tests.rs`), and hfont1228.c's turned modes.
//!
//! - Windows makes such a font on the device as where the DC only scales
//!   (#1254, #1281): its em is the height times the length of a logical
//!   unit up the font (along the escapement's up direction, through the
//!   whole transform), stretched along its baseline as a logical unit is
//!   there; what it answers in logical units is scaled back along those
//!   two directions. A turn of 180 degrees is a flip (`device_flip`).
//! - It is never fitted to the grid: its advances are the design widths at
//!   that scale. Turned by a right angle each is rounded to a whole pixel
//!   ("Hello, World" in DejaVu Sans at -16 under a turn of 90 degrees: 97,
//!   where the fitted 16 pixel em has 94); at any other angle, or sheared,
//!   to a sixteenth of one, and the line is scaled back as it goes (98).
//! - TEXTMETRIC's cell is not the upright one. Turned by a right angle it
//!   is the Windows ascent and descent (OS/2 usWinAscent and
//!   usWinDescent), at any other angle or sheared the design box's (head
//!   yMax and yMin), each on the device with 28/2048 of the em more and
//!   rounded up (DejaVu Sans at -16: 16 and 4 under a turn of 90 degrees,
//!   20 and 8 under one of 30 or a shear, where upright it is 15 and 4),
//!   then scaled back as the upright font's (`Font::text_metrics`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[allow(unused_imports)]
use super::*;

/// How a font lies on the device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turn {
    /// Its baseline along the page (or flipped, `device_flip`).
    #[default]
    Upright,
    /// Turned by a right angle, unsheared.
    Right,
    /// Turned by any other angle, or sheared.
    Any,
}

/// The extra on each side of a turned font's cell, in parts of the em
/// (fitted against round 1374: 1568 of 1625 ascents and descents).
const CELL_MARGIN: f64 = 28.0 / 2048.0;

/// How a font with this escapement (tenths of a degree) lies on a DC, and
/// where it is turned or sheared the device pixels a logical unit is along
/// its baseline and up it; None where it lies along the page. In
/// GM_COMPATIBLE by the escapement alone, where the font is square on the
/// device.
pub fn device_turn(attrs: &DcAttrs, escapement: i32) -> Option<((f64, f64), Turn)> {
    let (sin, cos) = (f64::from(escapement) / 10.0).to_radians().sin_cos();
    // (Logical units, y down: the baseline and up the font.)
    let (along, up) = ((cos, -sin), (-sin, -cos));
    if !attrs.advanced {
        let (across, high) = device_scale(attrs);
        let turn = turn_of(along, up);
        return (turn != Turn::Upright && (across - high).abs() <= 1e-6).then_some(((across, high), turn));
    }
    let [xx, yx, xy, yy] = gdipath::linear(attrs).map(f64::from);
    let on = |(x, y): (f64, f64)| (xx * x + xy * y, yx * x + yy * y);
    let (along, up) = (on(along), on(up));
    let turn = turn_of(along, up);
    (turn != Turn::Upright).then(|| ((along.0.hypot(along.1), up.0.hypot(up.1)), turn))
}

/// How a font whose baseline and up direction are these on the device lies.
fn turn_of(along: (f64, f64), up: (f64, f64)) -> Turn {
    let (a, u) = (along.0.hypot(along.1), up.0.hypot(up.1));
    if !(a.is_finite() && u.is_finite()) || a == 0.0 || u == 0.0 {
        return Turn::Upright;
    }
    // (f32 transforms: cos 30 degrees is not exact.)
    let near = |v: f64, of: f64| v.abs() <= 1e-4 * of;
    if !near(along.0 * up.0 + along.1 * up.1, a * u) {
        Turn::Any
    } else if near(along.1, a) {
        Turn::Upright
    } else if near(along.0, a) {
        Turn::Right
    } else {
        Turn::Any
    }
}

impl Font {
    /// A turned font's cell on the device, in pixels: its ascent and
    /// descent (the module's notes).
    pub(super) fn turned_cell(&self) -> (i32, i32) {
        let (ascent, descent) = match self.turn {
            Turn::Right => self.win_metrics(),
            _ => {
                let head = |at| f32::from(self.table_u16(b"head", at) as i16);
                (head(42), -head(38))
            }
        };
        let scale = f64::from(self.metric) / 65536.0;
        let margin = f64::from(self.upem()) * scale * CELL_MARGIN;
        let side = |units: f32| super::measure((f64::from(units) * scale + margin).ceil() as f32);
        (side(ascent), side(descent))
    }

    /// What GetGlyphOutline puts after the font's own matrix (`matrix`
    /// on the device, its em up the font and its stretch along it): the
    /// DC's transform (y up) with those lengths taken out, so the glyph is
    /// the device font turned or sheared as the DC draws it (DejaVu Sans
    /// at -16 under a turn of 30 degrees doubled: 'W' 33 by 33, advancing
    /// (27, 16); under a scale of 2 by 3 turned by 90 degrees 35 by 30,
    /// advancing (0, 32)). GM_COMPATIBLE: none (the escapement is the
    /// font's own).
    pub(super) fn turned_extra(&self, attrs: &DcAttrs) -> [f32; 4] {
        if !attrs.advanced {
            return [1.0, 0.0, 0.0, 1.0];
        }
        let [xx, yx, xy, yy] = gdipath::linear(attrs);
        let (sin, cos) = self.angle.sin_cos();
        let turn = [cos, sin, -sin, cos];
        let back = [cos, -sin, sin, cos];
        let lengths = [1.0 / self.across, 0.0, 0.0, 1.0 / self.up];
        mul(mul([xx, -yx, -xy, yy], turn), mul(lengths, back))
    }

    /// The glyph's advance on the device in sixteenths of a pixel: a font
    /// turned by other than a right angle or sheared places its glyphs so
    /// (the module's notes), any other at whole pixels (`device_advance`).
    pub fn device_sixteenths(&self, glyph: u16) -> i32 {
        if self.turn != Turn::Any {
            return self.device_advance(glyph) * 16;
        }
        let scale = (f64::from(self.metric) / 65536.0) as f32;
        ((self.data.horizontal(glyph).0 as f32 * scale * self.x_scale * 16.0).round() as i32).clamp(-16 * super::WIDEST, 16 * super::WIDEST) + 16 * i32::from(self.bold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dc(world: [f32; 4]) -> DcAttrs {
        let mut attrs = DcAttrs::default();
        attrs.advanced = true;
        attrs.world = [world[0], world[1], world[2], world[3], 0.0, 0.0];
        attrs
    }

    #[test]
    fn a_font_is_turned_by_the_transform_and_its_escapement_together() {
        let c30 = 0.866_025_4f32;
        let turn = |attrs: &DcAttrs, escapement| device_turn(attrs, escapement).map(|(_, t)| t);
        assert_eq!(turn(&dc([1.0, 0.0, 0.0, 1.0]), 0), None);
        assert_eq!(turn(&dc([0.0, 1.0, -1.0, 0.0]), 0), Some(Turn::Right));
        assert_eq!(turn(&dc([0.0, -1.0, 1.0, 0.0]), 0), Some(Turn::Right));
        assert_eq!(turn(&dc([c30, 0.5, -0.5, c30]), 0), Some(Turn::Any));
        // A turn of 180 degrees flips (`device_flip`); a turn undone by
        // the escapement lies along the page.
        assert_eq!(turn(&dc([-1.0, 0.0, 0.0, -1.0]), 0), None);
        assert_eq!(turn(&dc([0.0, 1.0, -1.0, 0.0]), 900), None);
        assert_eq!(turn(&dc([c30, 0.5, -0.5, c30]), 300), None);
        // A shear along the page turns the font's up direction.
        assert_eq!(turn(&dc([1.0, 0.0, 0.5, 1.0]), 0), Some(Turn::Any));
        assert_eq!(turn(&dc([1.0, 0.5, 0.0, 1.0]), 0), Some(Turn::Any));
        // GM_COMPATIBLE: the escapement alone.
        let compatible = DcAttrs::default();
        assert_eq!(turn(&compatible, 900), Some(Turn::Right));
        assert_eq!(turn(&compatible, 300), Some(Turn::Any));
        assert_eq!(turn(&compatible, 1800), None);
        assert_eq!(turn(&compatible, 0), None);
    }

    #[test]
    fn a_turned_font_is_as_long_as_a_logical_unit_along_its_baseline_and_up_it() {
        let scale = |world, escapement| device_turn(&dc(world), escapement).map(|((a, u), _)| ((a * 1e4).round() / 1e4, (u * 1e4).round() / 1e4));
        // Scaled by 2 by 3, then turned by 90 degrees; turned, then scaled.
        assert_eq!(scale([0.0, 2.0, -3.0, 0.0], 0), Some((2.0, 3.0)));
        assert_eq!(scale([0.0, 3.0, -2.0, 0.0], 0), Some((3.0, 2.0)));
        // Sheared: up the font is longer.
        assert_eq!(scale([1.0, 0.0, 0.5, 1.0], 0), Some((1.0, 1.118)));
        // An escapement of 90 degrees on a scale of 2 by 3: its baseline
        // up the page.
        assert_eq!(scale([2.0, 0.0, 0.0, 3.0], 900), Some((3.0, 2.0)));
    }
}
