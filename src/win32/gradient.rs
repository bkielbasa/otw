//! `GradientFill`'s arithmetic (GDI32's `GdiGradientFill`, MSIMG32's
//! `GradientFill`, #267): which pixels a gradient rectangle or triangle
//! covers and the value each gets, as Windows computes them.
//!
//! The evidence is Wine's DIB engine (`dlls/win32u/dibdrv`), whose results
//! `dlls/gdi32/tests/dib.c` checks against SHA-1 hashes of the bits Windows
//! draws: the same calls on a 512x512 DIB of every format. For the 32-,
//! 24- and 16-bit formats Wine's arithmetic gives Windows' hashes; for 8,
//! 4 and 1 bits a pixel the dithering differs ("Wine's 8-bit dithering
//! isn't identical to Windows", a `todo` there), and this follows Wine's.
//!
//! - A TRIVERTEX's channels are 16 bits; a pixel's 8 are the 16-bit
//!   interpolation divided by 256, truncated (no rounding).
//! - A rectangle spans from its left (top) vertex up to, not including,
//!   its right (bottom) one: the last column (row) never quite reaches the
//!   far vertex's colour. Each channel is
//!   `(c0 * (len - pos) + c1 * pos) / len / 256`, in unsigned 32-bit
//!   arithmetic.
//! - A triangle's rows run from its top vertex's y up to, not including,
//!   its bottom one's; each row from the left edge's x up to, not
//!   including, the right edge's (edges followed from right to left, the
//!   division truncating). Each channel is the barycentric mix
//!   `(c0 * l1 + c1 * l2 + c2 * (det - l1 - l2)) / det / 256`. A
//!   triangle with no area but rows to draw (two vertices the same, or
//!   in a line) fails.
//! - 16-bit destinations are dithered to 5 bits a channel with a 4x4
//!   Bayer matrix, paletted ones to the 27 colours of 0, 127 and 254 a
//!   channel with a 16x16 one (then the nearest palette entry).
//! - Into a 32-bit BI_RGB destination the alpha is interpolated and
//!   written as the colours are.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::{Rect, Region};

/// A TRIVERTEX: a point (device units once transformed) and its colour,
/// 16 bits a channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vertex {
    pub x: i32,
    pub y: i32,
    pub red: u16,
    pub green: u16,
    pub blue: u16,
    pub alpha: u16,
}

impl Vertex {
    /// The 16-byte TRIVERTEX (x, y, Red, Green, Blue, Alpha), the same in
    /// 32- and 64-bit processes.
    pub fn from_bytes(b: &[u8]) -> Vertex {
        let long = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let short = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        Vertex { x: long(0), y: long(4), red: short(8), green: short(10), blue: short(12), alpha: short(14) }
    }

    fn channels(&self) -> [u16; 4] {
        [self.red, self.green, self.blue, self.alpha]
    }
}

/// GdiGradientFill's ulMode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// GRADIENT_FILL_RECT_H (0): from the left vertex's colour to the right's.
    RectH,
    /// GRADIENT_FILL_RECT_V (1): from the top vertex's colour to the bottom's.
    RectV,
    /// GRADIENT_FILL_TRIANGLE (2).
    Triangle,
}

impl Mode {
    pub fn from_raw(mode: u32) -> Option<Mode> {
        match mode {
            0 => Some(Mode::RectH),
            1 => Some(Mode::RectV),
            2 => Some(Mode::Triangle),
            _ => None,
        }
    }

    /// The vertex indices of one GRADIENT_RECT or GRADIENT_TRIANGLE.
    pub fn indices(self) -> usize {
        if self == Mode::Triangle {
            3
        } else {
            2
        }
    }
}

/// What a destination pixel is made of, which decides the arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// 8 bits a channel (32 and 24 bits a pixel, a window, the screen):
    /// `0xAARRGGBB`, the alpha interpolated too (dropped where the
    /// destination has none).
    Argb,
    /// 16 bits a pixel: `0RRRRRGGGGGBBBBB`, dithered.
    Rgb555,
    /// A palette (8, 4 and 1 bits a pixel): `0x00RRGGBB` with each
    /// channel 0, 127 or 254, dithered; the palette's nearest entry is
    /// the pixel.
    Paletted,
}

/// GRADIENT_RECT's two vertices in the order Wine's (and Windows') fill
/// uses them, with the rectangle they cover: for a horizontal gradient
/// sorted by x, spanning from the left vertex's x up to the right one's
/// and between the two y; for a vertical one the other way round. `a`
/// and `b` are in device units.
pub fn rect_vertices(a: Vertex, b: Vertex, mode: Mode) -> ([Vertex; 2], Rect) {
    let (mut v0, mut v1) = if (mode == Mode::RectH && b.x < a.x) || (mode == Mode::RectV && b.y < a.y) { (b, a) } else { (a, b) };
    if mode == Mode::RectH {
        let (top, bottom) = (v0.y.min(v1.y), v0.y.max(v1.y));
        v0.y = top;
        v1.y = bottom;
    } else {
        let (left, right) = (v0.x.min(v1.x), v0.x.max(v1.x));
        v0.x = left;
        v1.x = right;
    }
    ([v0, v1], Rect::new(v0.x, v0.y, v1.x, v1.y))
}

/// GRADIENT_TRIANGLE's vertices (device units) sorted top to bottom
/// (ties as Wine's comparisons leave them) and the rectangle around them.
pub fn triangle_vertices(t: [Vertex; 3]) -> ([Vertex; 3], Rect) {
    let [v1, v2, v3] = t;
    let order = if v1.y > v2.y {
        if v3.y < v2.y {
            [v3, v2, v1]
        } else if v3.y < v1.y {
            [v2, v3, v1]
        } else {
            [v2, v1, v3]
        }
    } else if v3.y < v1.y {
        [v3, v1, v2]
    } else if v3.y < v2.y {
        [v1, v3, v2]
    } else {
        [v1, v2, v3]
    };
    let left = order[0].x.min(order[1].x).min(order[2].x);
    let right = order[0].x.max(order[1].x).max(order[2].x);
    (order, Rect::new(left, order[0].y, right, order[2].y))
}

/// Fill one gradient rectangle (`v` from [`rect_vertices`]) or triangle
/// (from [`triangle_vertices`]) over the pixels of `bounds` inside
/// `area` (the destination's clip and its surface), calling `plot` with
/// each pixel's value in `format`. False, drawing nothing, for a
/// triangle without area that has pixels to draw.
pub fn fill(v: &[Vertex], mode: Mode, bounds: Rect, area: &Region, format: Format, mut plot: impl FnMut(i32, i32, u32)) -> bool {
    let region = area.intersect_rect(&bounds);
    if region.is_empty() {
        return true;
    }
    match mode {
        Mode::RectH | Mode::RectV => {
            let (v0, v1) = (v[0], v[1]);
            for band in &region.rects {
                for y in band.top..band.bottom {
                    for x in band.left..band.right {
                        let (pos, len) = if mode == Mode::RectH {
                            (x.wrapping_sub(v0.x) as u32, v1.x.wrapping_sub(v0.x) as u32)
                        } else {
                            (y.wrapping_sub(v0.y) as u32, v1.y.wrapping_sub(v0.y) as u32)
                        };
                        let mix = |c: usize| -> u32 {
                            let (c0, c1) = (v0.channels()[c] as u32, v1.channels()[c] as u32);
                            c0.wrapping_mul(len.wrapping_sub(pos)).wrapping_add(c1.wrapping_mul(pos)) / len
                        };
                        plot(x, y, pixel(format, x, y, |c| mix(c) as i64));
                    }
                }
            }
        }
        Mode::Triangle => {
            let det = triangle_det(v);
            if det == 0 {
                return false;
            }
            for band in &region.rects {
                for y in band.top..band.bottom {
                    let (from, to) = triangle_row(v, y);
                    for x in from.max(band.left)..to.min(band.right) {
                        let (l1, l2) = triangle_weights(v, x, y);
                        let l3 = det as i64 - l1 - l2;
                        let mix = |c: usize| -> i64 {
                            let [c0, c1, c2] = [v[0].channels()[c], v[1].channels()[c], v[2].channels()[c]].map(i64::from);
                            (c0.wrapping_mul(l1).wrapping_add(c1.wrapping_mul(l2)).wrapping_add(c2.wrapping_mul(l3))) / det as i64
                        };
                        plot(x, y, pixel(format, x, y, mix));
                    }
                }
            }
        }
    }
    true
}

/// A pixel's value from its interpolated 16-bit channels (`mix(c)` for
/// red, green, blue and alpha), as Wine's gradient_rgb_* and
/// gradient_triangle_* make it: 8 bits truncated (and wrapped, as C's
/// conversion to a BYTE does), or dithered.
fn pixel(format: Format, x: i32, y: i32, mix: impl Fn(usize) -> i64) -> u32 {
    let (bx, by) = (x.rem_euclid(16) as usize, y.rem_euclid(16) as usize);
    match format {
        Format::Argb => {
            let byte = |c: usize| (mix(c) / 256) as u8 as u32;
            byte(3) << 24 | byte(0) << 16 | byte(1) << 8 | byte(2)
        }
        Format::Rgb555 => {
            let threshold = BAYER_4X4[by % 4][bx % 4] as i64;
            let five = |c: usize| ((mix(c) / 128 + threshold) as i32 / 16).clamp(0, 31) as u32;
            five(0) << 10 | five(1) << 5 | five(2)
        }
        Format::Paletted => {
            let threshold = BAYER_16X16[by][bx] as i64;
            let level = |c: usize| ((((mix(c) / 128 + threshold) / 256) as u8 as u32) * 127) & 0xFF;
            level(0) << 16 | level(1) << 8 | level(2)
        }
    }
}

/// A 5-5-5 pixel as 8 bits a channel, each 5 bits repeated into the low
/// 3 (Wine's gradient_rect_16 for 16-bit formats other than 5-5-5).
pub fn expand_555(value: u32) -> u32 {
    let five = |shift: u32| {
        let c = (value >> shift) & 0x1F;
        c << 3 | c >> 2
    };
    five(10) << 16 | five(5) << 8 | five(0)
}

/// The x on the edge from (x1, y1) to (x2, y2) at row y, the division
/// truncating; the edge followed from its right end, as Wine's
/// edge_coord (and Windows) does it.
fn edge_coord(y: i32, x1: i32, y1: i32, x2: i32, y2: i32) -> i32 {
    let (from_x, from_y) = if x2 > x1 { (x2, y2) } else { (x1, y1) };
    if y2 == y1 {
        return from_x;
    }
    from_x.wrapping_add(y.wrapping_sub(from_y).wrapping_mul(x2.wrapping_sub(x1)).wrapping_div(y2 - y1))
}

/// The columns `[from, to)` of a triangle's row y: between the long edge
/// (top to bottom vertex) and the upper or lower short one.
fn triangle_row(v: &[Vertex], y: i32) -> (i32, i32) {
    let x1 = if y < v[1].y { edge_coord(y, v[0].x, v[0].y, v[1].x, v[1].y) } else { edge_coord(y, v[1].x, v[1].y, v[2].x, v[2].y) };
    let x2 = edge_coord(y, v[0].x, v[0].y, v[2].x, v[2].y);
    (x1.min(x2), x1.max(x2))
}

/// The triangle's determinant (twice its signed area), in 32 bits.
fn triangle_det(v: &[Vertex]) -> i32 {
    (v[2].y.wrapping_sub(v[1].y))
        .wrapping_mul(v[2].x.wrapping_sub(v[0].x))
        .wrapping_sub((v[2].x.wrapping_sub(v[1].x)).wrapping_mul(v[2].y.wrapping_sub(v[0].y)))
}

/// The barycentric weights of the first two vertices at (x, y), times the
/// determinant (computed in 32 bits, as Wine's are).
fn triangle_weights(v: &[Vertex], x: i32, y: i32) -> (i64, i64) {
    let l1 = (v[1].y.wrapping_sub(v[2].y))
        .wrapping_mul(x.wrapping_sub(v[2].x))
        .wrapping_sub((v[1].x.wrapping_sub(v[2].x)).wrapping_mul(y.wrapping_sub(v[2].y)));
    let l2 = (v[2].y.wrapping_sub(v[0].y))
        .wrapping_mul(x.wrapping_sub(v[2].x))
        .wrapping_sub((v[2].x.wrapping_sub(v[0].x)).wrapping_mul(y.wrapping_sub(v[2].y)));
    (l1 as i64, l2 as i64)
}

/// The ordered dither of 16-bit gradients (5 bits a channel).
const BAYER_4X4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// The ordered dither of paletted gradients.
const BAYER_16X16: [[u8; 16]; 16] = [
    [0, 128, 32, 160, 8, 136, 40, 168, 2, 130, 34, 162, 10, 138, 42, 170],
    [192, 64, 224, 96, 200, 72, 232, 104, 194, 66, 226, 98, 202, 74, 234, 106],
    [48, 176, 16, 144, 56, 184, 24, 152, 50, 178, 18, 146, 58, 186, 26, 154],
    [240, 112, 208, 80, 248, 120, 216, 88, 242, 114, 210, 82, 250, 122, 218, 90],
    [12, 140, 44, 172, 4, 132, 36, 164, 14, 142, 46, 174, 6, 134, 38, 166],
    [204, 76, 236, 108, 196, 68, 228, 100, 206, 78, 238, 110, 198, 70, 230, 102],
    [60, 188, 28, 156, 52, 180, 20, 148, 62, 190, 30, 158, 54, 182, 22, 150],
    [252, 124, 220, 92, 244, 116, 212, 84, 254, 126, 222, 94, 246, 118, 214, 86],
    [3, 131, 35, 163, 11, 139, 43, 171, 1, 129, 33, 161, 9, 137, 41, 169],
    [195, 67, 227, 99, 203, 75, 235, 107, 193, 65, 225, 97, 201, 73, 233, 105],
    [51, 179, 19, 147, 59, 187, 27, 155, 49, 177, 17, 145, 57, 185, 25, 153],
    [243, 115, 211, 83, 251, 123, 219, 91, 241, 113, 209, 81, 249, 121, 217, 89],
    [15, 143, 47, 175, 7, 135, 39, 167, 13, 141, 45, 173, 5, 133, 37, 165],
    [207, 79, 239, 111, 199, 71, 231, 103, 205, 77, 237, 109, 197, 69, 229, 101],
    [63, 191, 31, 159, 55, 183, 23, 151, 61, 189, 29, 157, 53, 181, 21, 149],
    [255, 127, 223, 95, 247, 119, 215, 87, 253, 125, 221, 93, 245, 117, 213, 85],
];

#[cfg(test)]
pub(crate) mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    fn vertex(x: i32, y: i32, red: u16, green: u16, blue: u16, alpha: u16) -> Vertex {
        Vertex { x, y, red, green, blue, alpha }
    }

    /// The pixels a gradient plots inside `area`, sorted by (x, y), and
    /// whether it succeeded.
    fn draw(v: &[Vertex], mode: Mode, bounds: Rect, area: Rect, format: Format) -> (bool, Vec<(i32, i32, u32)>) {
        let mut pixels = Vec::new();
        let ok = fill(v, mode, bounds, &Region::from_rect(area), format, |x, y, value| pixels.push((x, y, value)));
        pixels.sort();
        (ok, pixels)
    }

    const EVERYWHERE: Rect = Rect::new(-100, -100, 100, 100);

    fn rect(a: Vertex, b: Vertex, mode: Mode, format: Format) -> Vec<(i32, i32, u32)> {
        let (v, bounds) = rect_vertices(a, b, mode);
        draw(&v, mode, bounds, EVERYWHERE, format).1
    }

    fn triangle(t: [Vertex; 3], format: Format) -> (bool, Vec<(i32, i32, u32)>) {
        let (v, bounds) = triangle_vertices(t);
        draw(&v, Mode::Triangle, bounds, EVERYWHERE, format)
    }

    #[test]
    fn a_horizontal_rectangle_runs_from_the_left_colour_and_stops_short_of_the_right() {
        // Red 0xFF00 to 0 over four columns: 0xFF00 * (4 - x) / 4 / 256,
        // truncated: 255, 191, 127, 63, and the alpha from 0x8000 the
        // same way; the right vertex's column (x = 4) is not drawn, nor
        // the lower vertex's row (y = 2).
        let pixels = rect(vertex(0, 0, 0xFF00, 0, 0, 0x8000), vertex(4, 2, 0, 0, 0, 0), Mode::RectH, Format::Argb);
        let want: Vec<(i32, i32, u32)> =
            (0..4).flat_map(|x| (0..2).map(move |y| (x, y, [0x80FF_0000, 0x60BF_0000, 0x407F_0000, 0x203F_0000][x as usize]))).collect();
        assert_eq!(pixels, want);
        // The vertices the other way round: sorted by x, the colours go
        // with them.
        assert_eq!(rect(vertex(4, 2, 0, 0, 0, 0), vertex(0, 0, 0xFF00, 0, 0, 0x8000), Mode::RectH, Format::Argb), want);
        // Upside down: the rows between the two y.
        assert_eq!(rect(vertex(0, 2, 0xFF00, 0, 0, 0x8000), vertex(4, 0, 0, 0, 0, 0), Mode::RectH, Format::Argb), want);
    }

    #[test]
    fn a_vertical_rectangle_runs_from_the_top_colour_down() {
        // Green and alpha 0xFF00 at the top, blue at the bottom (y = 4).
        let pixels = rect(vertex(3, 4, 0, 0, 0xFF00, 0), vertex(0, 0, 0, 0xFF00, 0, 0xFF00), Mode::RectV, Format::Argb);
        let want: Vec<(i32, i32, u32)> =
            (0..3).flat_map(|x| (0..4).map(move |y| (x, y, [0xFF00_FF00, 0xBF00_BF3F, 0x7F00_7F7F, 0x3F00_3FBF][y as usize]))).collect();
        assert_eq!(pixels, want);
    }

    #[test]
    fn a_channel_is_its_16_bits_divided_by_256_truncated() {
        // 0x80FF is 0x80 and 0x00FF is 0: the high byte, never rounded up.
        let colour = vertex(0, 0, 0x80FF, 0x00FF, 0xFFFF, 0x7F80);
        assert_eq!(rect(colour, Vertex { x: 1, y: 1, ..colour }, Mode::RectH, Format::Argb), [(0, 0, 0x7F80_00FF)]);
    }

    #[test]
    fn an_empty_rectangle_draws_nothing() {
        assert!(rect(vertex(3, 0, 0xFF00, 0, 0, 0), vertex(3, 9, 0, 0, 0, 0), Mode::RectH, Format::Argb).is_empty());
        assert!(rect(vertex(0, 5, 0xFF00, 0, 0, 0), vertex(9, 5, 0, 0, 0, 0), Mode::RectV, Format::Argb).is_empty());
    }

    #[test]
    fn a_triangle_fills_its_rows_from_the_left_edge_to_short_of_the_right() {
        // Red at (0, 0), green at (4, 0), blue at (0, 4): rows 0 to 3 of
        // 4, 3, 2 and 1 pixels. The determinant is 16; at (1, 1) the
        // weights are 8, 4 and 4: 0xFF00 * 8 / 16 / 256 = 127 red, 63
        // green and 63 blue.
        let (ok, pixels) = triangle([vertex(0, 4, 0, 0, 0xFF00, 0), vertex(0, 0, 0xFF00, 0, 0, 0), vertex(4, 0, 0, 0xFF00, 0, 0)], Format::Argb);
        assert!(ok);
        let at = |x: i32, y: i32| pixels.iter().find(|p| (p.0, p.1) == (x, y)).map(|p| p.2);
        assert_eq!(pixels.len(), 4 + 3 + 2 + 1);
        for y in 0..4 {
            assert_eq!((0..5).filter(|&x| at(x, y).is_some()).count(), 4 - y as usize, "row {y}");
        }
        assert_eq!(at(0, 0), Some(0xFF_0000));
        assert_eq!(at(1, 0), Some(0xBF_3F00));
        assert_eq!(at(3, 0), Some(0x3F_BF00));
        assert_eq!(at(1, 1), Some(0x7F_3F3F));
        assert_eq!(at(0, 3), Some(0x3F_00BF));
    }

    #[test]
    fn a_triangle_without_area_fails_only_when_it_has_rows_to_draw() {
        let red = vertex(0, 0, 0xFF00, 0, 0, 0);
        let corner = vertex(2, 2, 0, 0xFF00, 0, 0);
        // Two vertices the same (Wine's tests of Windows: {0, 1, 1}).
        assert_eq!(triangle([red, corner, corner], Format::Argb), (false, Vec::new()));
        // All three the same ({1, 1, 1}), or upright on one column:
        // nothing to draw, so no failure.
        assert_eq!(triangle([corner, corner, corner], Format::Argb), (true, Vec::new()));
        let column = [vertex(5, 0, 0, 0, 0, 0), vertex(5, 3, 0, 0, 0, 0), vertex(5, 9, 0, 0, 0, 0)];
        assert_eq!(triangle(column, Format::Argb), (true, Vec::new()));
        // Clipped away: nothing to draw either.
        let (v, bounds) = triangle_vertices([red, corner, corner]);
        assert_eq!(draw(&v, Mode::Triangle, bounds, Rect::new(10, 10, 20, 20), Format::Argb), (true, Vec::new()));
    }

    #[test]
    fn only_the_pixels_inside_the_area_are_plotted_and_keep_their_colours() {
        let (v, bounds) = rect_vertices(vertex(0, 0, 0xFF00, 0, 0, 0), vertex(4, 1, 0, 0, 0, 0), Mode::RectH);
        let (ok, pixels) = draw(&v, Mode::RectH, bounds, Rect::new(1, 0, 3, 5), Format::Argb);
        assert!(ok);
        assert_eq!(pixels, [(1, 0, 0xBF_0000), (2, 0, 0x7F_0000)]);
    }

    #[test]
    fn sixteen_bit_pixels_are_dithered_to_five_bits_by_a_4x4_bayer_matrix() {
        // Red 0x8400: 0x8400 / 128 = 264, plus the matrix's 0 to 15, / 16:
        // 16 where the threshold is under 8, else 17.
        let flat = vertex(0, 0, 0x8400, 0, 0xFF00, 0);
        let pixels = rect(flat, Vertex { x: 4, y: 2, ..flat }, Mode::RectH, Format::Rgb555);
        let red = |x: i32, y: i32| pixels.iter().find(|p| (p.0, p.1) == (x, y)).unwrap().2 >> 10;
        assert_eq!([red(0, 0), red(1, 0), red(2, 0), red(3, 0)], [16, 17, 16, 17]);
        assert_eq!([red(0, 1), red(1, 1), red(2, 1), red(3, 1)], [17, 16, 17, 16]);
        // Blue 0xFF00: 510 + 0 to 15, / 16: 31 or 32, held at 31.
        assert!(pixels.iter().all(|p| p.2 & 0x1F == 31));
        // As 8 bits a channel: each 5 repeated into the low 3.
        assert_eq!(expand_555(16 << 10 | 31 << 5 | 1), 0x84_FF08);
    }

    #[test]
    fn paletted_pixels_are_dithered_to_0_127_or_254_by_a_16x16_bayer_matrix() {
        // Red 0xC000: 384 plus the threshold (0 to 255), / 256: 1 (127)
        // under 128, else 2 (254); green 0x8000: 256 + it, always 127.
        // Row 0's thresholds: 0, 128, 32, 160.
        let flat = vertex(0, 0, 0xC000, 0x8000, 0, 0);
        let pixels = rect(flat, Vertex { x: 4, y: 1, ..flat }, Mode::RectH, Format::Paletted);
        let values: Vec<u32> = pixels.iter().map(|p| p.2).collect();
        assert_eq!(values, [0x7F_7F00, 0xFE_7F00, 0x7F_7F00, 0xFE_7F00]);
    }

    #[test]
    fn a_trivertex_is_read_as_two_longs_and_four_shorts() {
        let bytes = [0xFF, 0xFF, 0xFF, 0xFF, 7, 0, 0, 0, 0x34, 0x12, 0x78, 0x56, 0xBC, 0x9A, 0xF0, 0xDE];
        assert_eq!(Vertex::from_bytes(&bytes), vertex(-1, 7, 0x1234, 0x5678, 0x9ABC, 0xDEF0));
        assert_eq!(Mode::from_raw(2), Some(Mode::Triangle));
        assert_eq!(Mode::from_raw(3), None);
    }

    // ── Windows' own results: Wine's dlls/gdi32/tests/dib.c ──
    //
    // draw_graphics() fills a 512x512 bottom-up DIB of each format with
    // 0xCC bytes, draws two GRADIENT_FILL_RECT_H rectangles, moves the
    // vertices 250 down and draws them as GRADIENT_FILL_RECT_V ones, and
    // compares the SHA-1 of the bits with the one recorded on Windows;
    // then the same with seven triangles, moved 100 down, and seven more.
    // These are those calls and Windows' hashes (dib.c of Wine 10.20).

    pub(crate) fn dib_c_rects() -> (Vec<Vertex>, [[usize; 2]; 2]) {
        let v = vec![
            vertex(1, 1, 0xff00, 0x8000, 0x0000, 0x8000),
            vertex(200, 200, 0x0000, 0x0000, 0xff00, 0xff00),
            vertex(180, 180, 0x1234, 0x5678, 0x9abc, 0xdef0),
            vertex(300, 300, 0xff00, 0xff00, 0xff00, 0x0000),
        ];
        (v, [[0, 1], [2, 3]])
    }

    pub(crate) fn dib_c_triangles() -> (Vec<Vertex>, [[usize; 3]; 14]) {
        let v = vec![
            vertex(250, 0, 0xff00, 0x0000, 0xff00, 0xff00),
            vertex(500, 500, 0x0000, 0xff00, 0x0000, 0xff00),
            vertex(0, 500, 0x0000, 0x0000, 0xff00, 0xff00),
            vertex(10, 0, 0x8000, 0x0000, 0x8000, 0x8000),
            vertex(0, 20, 0xff00, 0xff00, 0xff00, 0x0000),
            vertex(5, 30, 0x4000, 0xc000, 0x7000, 0x9000),
            vertex(30, 0, 0x9000, 0x8800, 0xcc00, 0xff00),
            vertex(5, 12, 0x9900, 0xaa00, 0xbb00, 0xcc00),
            vertex(0, 30, 0x5000, 0xd000, 0x9000, 0xbb00),
            vertex(35, 3, 0xaa00, 0x6500, 0x4300, 0x2100),
            vertex(50, 6, 0x9800, 0x9800, 0x9800, 0x2000),
            vertex(60, 10, 0x0100, 0x0200, 0x0300, 0x3000),
            vertex(60, 2, 0x0700, 0x0800, 0x0900, 0xff00),
            vertex(73, 10, 0x9900, 0x8800, 0x7700, 0xff00),
            vertex(66, 23, 0x1100, 0x2200, 0x3300, 0xff00),
            vertex(80, 1, 0xa000, 0x6000, 0x4000, 0x2000),
            vertex(76, 9, 0x7000, 0x5000, 0x3000, 0x1000),
            vertex(85, 23, 0x3300, 0x3300, 0x3300, 0x3300),
            vertex(90, 4, 0x4400, 0x5500, 0x6600, 0x9900),
            vertex(95, 12, 0x4500, 0x5600, 0x6700, 0x9900),
            vertex(85, 14, 0x4600, 0x5700, 0x6800, 0x9900),
        ];
        let t = [
            [0, 1, 2],
            [3, 4, 5],
            [6, 7, 8],
            [9, 10, 11],
            [12, 13, 14],
            [15, 16, 17],
            [18, 19, 20],
            [2, 1, 0],
            [3, 5, 4],
            [7, 6, 8],
            [10, 11, 9],
            [14, 13, 12],
            [17, 15, 16],
            [19, 20, 18],
        ];
        (v, t)
    }

    /// dib.c's two pictures (rectangles, triangles) in a 512x512
    /// bottom-up DIB of `bpp` bits a pixel (32 with or without alpha, 24
    /// or 16) that starts as 0xCC bytes: the SHA-1 of each, in hex.
    fn dib_c_hashes(bpp: usize, alpha: bool) -> [String; 2] {
        dib_c_hashes_packed(bpp, alpha, |value| value)
    }

    /// The same with each pixel's value (0xAARRGGBB, or 5-5-5 at 16 bits)
    /// made the DIB's pixel by `pack`.
    fn dib_c_hashes_packed(bpp: usize, alpha: bool, pack: impl Fn(u32) -> u32) -> [String; 2] {
        let format = if bpp == 16 { Format::Rgb555 } else { Format::Argb };
        let (stride, size) = (512 * bpp / 8, bpp / 8);
        let area = Region::from_rect(Rect::new(0, 0, 512, 512));
        let mut pictures = Vec::new();
        for picture in 0..2 {
            let mut bits = vec![0xCCu8; stride * 512];
            let mut plot = |v: &[Vertex], mode: Mode, bounds: Rect| {
                let mut v = v.to_vec();
                if !alpha {
                    v.iter_mut().for_each(|v| v.alpha = 0);
                }
                fill(&v, mode, bounds, &area, format, |x, y, value| {
                    let at = (511 - y) as usize * stride + x as usize * size;
                    bits[at..at + size].copy_from_slice(&pack(value).to_le_bytes()[..size]);
                });
            };
            if picture == 0 {
                let (mut v, rects) = dib_c_rects();
                for mode in [Mode::RectH, Mode::RectV] {
                    for [a, b] in rects {
                        let (sorted, bounds) = rect_vertices(v[a], v[b], mode);
                        plot(&sorted, mode, bounds);
                    }
                    v.iter_mut().for_each(|v| v.y += 250);
                }
            } else {
                let (mut v, triangles) = dib_c_triangles();
                for half in triangles.chunks(7) {
                    for &[a, b, c] in half {
                        let (sorted, bounds) = triangle_vertices([v[a], v[b], v[c]]);
                        plot(&sorted, Mode::Triangle, bounds);
                    }
                    v.iter_mut().for_each(|v| v.y += 100);
                }
            }
            pictures.push(crate::win32::cryptapi::sha1(&bits).iter().map(|b| format!("{b:02x}")).collect::<String>());
        }
        [pictures[0].clone(), pictures[1].clone()]
    }

    /// Windows' hashes of the two pictures: sha1_graphics_a8r8g8b8[57]
    /// and [58] in dib.c.
    pub(crate) const WINDOWS_A8R8G8B8: [&str; 2] = ["e462052a03dbe4ec3814db7700e166d00d4d686f", "a27917d4db49ce77989fae246015aeb2a28520ee"];
    /// sha1_graphics_a8r8g8b8_bitfields[57] and [58] (masks 0xFF0000,
    /// 0xFF00, 0xFF): the same colours, alpha 0.
    pub(crate) const WINDOWS_A8R8G8B8_BITFIELDS: [&str; 2] = ["0cda6b3297003b3ccd6d5baa17e1ca9bb7c56f08", "b2c8e1ebb9435031fe068442f479d1304096e79f"];
    /// sha1_graphics_24[57] and [58].
    pub(crate) const WINDOWS_24: [&str; 2] = ["354b92008a8409c62d0fa1dff1532c5943aa37a2", "8dc9cb7deae5c24d1eae004d53893fa6caf4723c"];
    /// sha1_graphics_r5g5b5[56] and [57].
    pub(crate) const WINDOWS_R5G5B5: [&str; 2] = ["295ec16530126046790fb734e99f86f5b3b74ed8", "d98b0561010606b55a1b9b85fbc93640f681d256"];

    #[test]
    fn rectangles_and_triangles_in_32_bits_with_alpha_are_windows_bit_for_bit() {
        assert_eq!(dib_c_hashes(32, true), WINDOWS_A8R8G8B8);
    }

    #[test]
    fn with_bitfields_the_32_bit_alpha_is_0_as_on_windows() {
        assert_eq!(dib_c_hashes(32, false), WINDOWS_A8R8G8B8_BITFIELDS);
    }

    #[test]
    fn rectangles_and_triangles_in_24_bits_are_windows_bit_for_bit() {
        assert_eq!(dib_c_hashes(24, true), WINDOWS_24);
    }

    #[test]
    fn dithered_16_bit_rectangles_and_triangles_are_windows_bit_for_bit() {
        assert_eq!(dib_c_hashes(16, true), WINDOWS_R5G5B5);
    }

    /// sha1_graphics_a8b8g8r8[57] and [58] (masks 0xFF, 0xFF00, 0xFF0000).
    pub(crate) const WINDOWS_A8B8G8R8: [&str; 2] = ["87f57a31253a38dbf3dc3070473328fa04b68a48", "db64cc4d830fc35ed170b53943e722b2342954d4"];
    /// sha1_graphics_r10g10b10[57] and [58].
    pub(crate) const WINDOWS_R10G10B10: [&str; 2] = ["8ea5d7e4bebc40a1d91b04b12e1c11a42c188095", "317521e576801acaea62c76fe16813cdfe20f4ad"];
    /// sha1_graphics_r6g6b6[57] and [58] (masks 0x3F000, 0xFC0, 0x3F).
    pub(crate) const WINDOWS_R6G6B6: [&str; 2] = ["aecb242c31f31a90f071b6455ea7d808d4ea22e3", "77ea86e51a94b11a8081b29696cb4115687843e3"];
    /// sha1_graphics_r4g4b4[56] and [57] (16 bits, masks 0xF00, 0xF0, 0xF).
    pub(crate) const WINDOWS_R4G4B4: [&str; 2] = ["7587a9c87cab1eca827807f351bb67ca184d1ac5", "b53ef0b5c674822e784903a9dbdd3b386d9f2350"];

    #[test]
    fn colours_put_into_narrower_fields_by_their_top_bits_are_windows_bit_for_bit() {
        // Wine's put_field: each 8-bit channel's top bits, into its mask.
        // 32-bit masks of 6 bits take the 8-bit gradient; 16-bit ones the
        // dithered 5-5-5 one, widened to 8 bits a channel first.
        let six = |argb: u32| (argb >> 18 & 0x3F) << 12 | (argb >> 10 & 0x3F) << 6 | (argb >> 2 & 0x3F);
        assert_eq!(dib_c_hashes_packed(32, false, six), WINDOWS_R6G6B6);
        let four = |rgb555: u32| {
            let rgb = expand_555(rgb555);
            (rgb >> 20 & 0xF) << 8 | (rgb >> 12 & 0xF) << 4 | (rgb >> 4 & 0xF)
        };
        assert_eq!(dib_c_hashes_packed(16, true, four), WINDOWS_R4G4B4);
    }
}
