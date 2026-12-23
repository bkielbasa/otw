//! The metric mapping modes' extents and LPtoDP/DPtoLP's arithmetic
//! (#1454), as measured on Windows (scripts/windows-oracle/ext1454.c;
//! Server 2025 and 2022 at 1024 x 768 and 96 dpi, run 51157302865).
//!
//! SetMapMode's MM_LOMETRIC, MM_HIMETRIC, MM_LOENGLISH, MM_HIENGLISH and
//! MM_TWIPS take the window extent from the screen's size, not from a
//! 96 dpi ratio: its width and height in micrometres (1024 x 768 pixels
//! at 96 dpi is 270933 x 203200, an enhanced metafile's szlMicrometers)
//! in the mode's units, to the nearest (2709 x 2032 tenths of a
//! millimetre, 1067 x 800 hundredths of an inch, 15360 x 11520 twips),
//! on a viewport of (HORZRES, -VERTRES). MM_ISOTROPIC entered from any
//! other mode takes MM_LOMETRIC's extents (not fitted to one scale);
//! SetMapMode to the mode the DC is in changes nothing (MM_ISOTROPIC's
//! own extents stay); MM_ANISOTROPIC keeps the extents it finds.
//!
//! LPtoDP and DPtoLP go through the mapping as a matrix of floats: a
//! point is mapped by `viewport / window` in single precision and its
//! device point is the nearest sixteenth of a pixel rounded half up (a
//! 64-bit program's; a 32-bit program's gdi32 cuts the sixteenths down
//! towards zero), so MM_HIMETRIC's 13 is 0.4913 pixels, 8 sixteenths
//! and pixel 1 for a 64-bit program, 7 sixteenths and pixel 0 for a
//! 32-bit one. DPtoLP maps by the matrix's inverse taken in single
//! precision (the diagonal over its determinant) and rounds half away
//! from zero: MM_LOMETRIC's device 1 is 2.6455 tenths, 3; device y 24 is
//! -63.5, -64; MM_TWIPS's device 1000000 is 14999999 twips, the inverse
//! a little under 15.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::DcAttrs;

/// The extents SetMapMode gives a metric mode (2 MM_LOMETRIC to 6
/// MM_TWIPS) on a screen of `screen` pixels at 96 dpi: (window,
/// viewport).
pub fn metric_extents(mode: u32, screen: (i32, i32)) -> Option<((i32, i32), (i32, i32))> {
    // Units per metre, as a fraction: tenths and hundredths of a
    // millimetre, hundredths and thousandths of an inch, twips.
    let (num, den): (i64, i64) = match mode {
        2 => (10_000, 1),
        3 => (100_000, 1),
        4 => (1_000_000, 254),
        5 => (10_000_000, 254),
        6 => (14_400_000, 254),
        _ => return None,
    };
    // Micrometres to units, the nearest (a half up).
    let units = |pixels: i32| {
        let micrometres = i64::from(super::screen_um(pixels));
        let (n, d) = (micrometres * num, 1_000_000 * den);
        ((2 * n + d) / (2 * d)) as i32
    };
    Some(((units(screen.0), units(screen.1)), (screen.0, -screen.1)))
}

/// Whether a DC that scales `across` and `up` (device pixels a logical
/// unit, `ttfont::device_scale`) makes a square font in GM_ADVANCED, not
/// one stretched on the device (`ttfont::device_stretched`). The metric
/// modes scale the two a little apart (MM_LOMETRIC 1024/2709 across and
/// 768/2032 down, 1.2 in 10000; MM_LOENGLISH 1024/1067 and 768/800, 3.1
/// in 10000), and Windows' fonts there are square: fitted to the grid,
/// their measures those of a square font (hfont1254.c rounds 1281 and
/// 1354, `adv+lometric` and `adv+loenglish`, measured on the same 1024 x
/// 768 runners). The nearest stretch measured as stretched is half again
/// (w1.5y1); where between the two Windows tells them apart is not
/// measured: a part in a thousand here.
pub fn square(across: f64, up: f64) -> bool {
    (across - up).abs() <= 1e-3 * across.abs().max(up.abs())
}

/// Half away from zero, held in an `i32`.
fn round_away(v: f64) -> i32 {
    (v.abs() + 0.5).floor().copysign(v).clamp(i32::MIN as f64, i32::MAX as f64) as i32
}

/// Device measures taken back to logical units on a DC that scales
/// `across` and `up` device pixels a logical unit along the page and up
/// it: a font's metrics, extents and widths there (#1441, #1472, #1481),
/// as measured on Windows (scripts/windows-oracle/ext1454.c rounds 1441
/// and 1441b, runs 51190068493 and 51190827524). Each is the measure
/// times an inverse of the scale held in single precision, half away
/// from zero:
///
/// - TEXTMETRIC's measures by DPtoLP's inverse (`dp_to_lp_api`: each
///   scale the other over the determinant), which depends on the other
///   axis: MS Sans Serif's cell of 13 at two thirds up the page is 19
///   (1.4999999 x 13) where a unit is a third or four thirds along it, 20
///   where it is one. Where the two scales are alike (MM_ISOTROPIC or
///   not, a world transform too) by the reciprocal: 1 / (2/3) is 1.5, 20.
///   But a TrueType font's design measures (its em, average and greatest
///   width) by the inverse there too (`design_x`/`design_y`; ext1454.c
///   round 1487, run 51212136297, #1487): DejaVu Serif's box of 23 pixels
///   at two thirds is 34, of 5.75 at a tenth 57. The stock System font's
///   widths are TEXTMETRIC's (#1488).
/// - Extents and widths (GetTextExtentPoint32, GetCharWidth32,
///   GetTextExtentExPoint) by the reciprocal always: that cell's extent
///   is 20 at a third along the page too; at 7/4, 1.7499999, 'H' of 10
///   pixels is 17.
///
/// The mapping mode does not matter, only the scales.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Back {
    across: f32,
    up: f32,
}

impl Back {
    pub fn new(across: f32, up: f32) -> Back {
        Back { across: across.abs(), up: up.abs() }
    }

    /// TEXTMETRIC's measures along the page.
    pub fn metric_x(self, v: f64) -> i32 {
        take(v, metric_inverse(self.up, self.across))
    }

    /// TEXTMETRIC's measures up the page.
    pub fn metric_y(self, v: f64) -> i32 {
        take(v, metric_inverse(self.across, self.up))
    }

    /// A TrueType font's design measures along the page (its em, average
    /// and greatest width): by DPtoLP's inverse always, alike scales too.
    pub fn design_x(self, v: f64) -> i32 {
        take(v, self.up / (self.up * self.across))
    }

    /// A TrueType font's design measures up the page (its em, its
    /// external leading).
    pub fn design_y(self, v: f64) -> i32 {
        take(v, self.across / (self.across * self.up))
    }

    /// Extents and widths along the page.
    pub fn x(self, v: f64) -> i32 {
        take(v, 1.0 / self.across)
    }

    /// Extents up the page.
    pub fn y(self, v: f64) -> i32 {
        take(v, 1.0 / self.up)
    }
}

/// The inverse of `this` scale for TEXTMETRIC, beside the `other` one.
fn metric_inverse(other: f32, this: f32) -> f32 {
    if other.abs() == this.abs() {
        1.0 / this
    } else {
        other / (other * this)
    }
}

fn take(v: f64, by: f32) -> i32 {
    round_away(f64::from(v as f32 * by))
}

impl DcAttrs {
    /// Whether LPtoDP and DPtoLP go through the mapping's float matrix
    /// here: a mapping that scales, with no world transform.
    fn float_mapping(&self) -> bool {
        self.map_mode != 1 && self.world == super::IDENTITY && self.window_ext.0 != 0 && self.window_ext.1 != 0
    }

    /// LPtoDP of a point: through the mapping in single precision to the
    /// nearest sixteenth of a pixel (cut down for a 32-bit program,
    /// `wide` false), then to the pixel a half up.
    pub fn lp_to_dp_api(&self, x: i32, y: i32, wide: bool) -> (i32, i32) {
        if !self.float_mapping() {
            return self.lp_to_dp(x, y);
        }
        let axis = |v: i32, org: i32, viewport: i32, window: i32, device_org: i32| {
            let m = viewport as f32 / window as f32;
            let p = (v.wrapping_sub(org) as f32 * m) as f64 * 16.0;
            let sixteenths = if wide { (p + 0.5).floor() } else { p.trunc() };
            let pixel = ((sixteenths + 8.0) / 16.0).floor();
            (pixel.clamp(i32::MIN as f64, i32::MAX as f64) as i32).wrapping_add(device_org)
        };
        let dx = axis(x, self.window_org.0, self.viewport_ext.0, self.window_ext.0, self.viewport_org.0);
        let dy = axis(y, self.window_org.1, self.viewport_ext.1, self.window_ext.1, self.viewport_org.1);
        (self.mirror_x(dx), dy)
    }

    /// DPtoLP of a point: by the single precision inverse of the
    /// mapping's matrix, half away from zero.
    pub fn dp_to_lp_api(&self, x: i32, y: i32) -> (i32, i32) {
        if !self.float_mapping() || self.viewport_ext.0 == 0 || self.viewport_ext.1 == 0 {
            return self.dp_to_lp(x, y);
        }
        let m11 = self.viewport_ext.0 as f32 / self.window_ext.0 as f32;
        let m22 = self.viewport_ext.1 as f32 / self.window_ext.1 as f32;
        let det = m11 * m22;
        let (i11, i22) = (m22 / det, m11 / det);
        let x = self.mirror_x(x);
        let lx = round_away((x.wrapping_sub(self.viewport_org.0) as f32 * i11) as f64);
        let ly = round_away((y.wrapping_sub(self.viewport_org.1) as f32 * i22) as f64);
        (lx.wrapping_add(self.window_org.0), ly.wrapping_add(self.window_org.1))
    }
}
