//! Software raster engine behind the GDI32 layer.
//!
//! Everything here is host-side and independent of the CPU backend: surfaces
//! of `0x00RRGGBB` pixels, rectangle-list clip regions, Win32 binary (ROP2)
//! and ternary (ROP3) raster operations, Bresenham lines, scanline polygon and
//! ellipse fills, flood fill, bit-block transfers and a proportional bitmap
//! font. The Win32 layer translates logical coordinates, `COLORREF`s and
//! object handles into calls on these primitives.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::OnceLock;

/// A pixel in `0x00RRGGBB` form.
pub type Rgb = u32;

/// Convert a Win32 `COLORREF` (`0x00BBGGRR`) into an [`Rgb`] pixel.
pub fn colorref_to_rgb(color: u32) -> Rgb {
    let r = color & 0xFF;
    let g = (color >> 8) & 0xFF;
    let b = (color >> 16) & 0xFF;
    (r << 16) | (g << 8) | b
}

/// Convert an [`Rgb`] pixel into a Win32 `COLORREF`.
pub fn rgb_to_colorref(rgb: Rgb) -> u32 {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    r | (g << 8) | (b << 16)
}

/// Half-open rectangle `[left, right) x [top, bottom)`, like a Win32 `RECT`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn sized(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self::new(x, y, x + width, y + height)
    }

    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    /// Swap reversed edges so `left <= right` and `top <= bottom`.
    pub fn normalized(&self) -> Self {
        Self::new(
            self.left.min(self.right),
            self.top.min(self.bottom),
            self.left.max(self.right),
            self.top.max(self.bottom),
        )
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn intersect(&self, other: &Rect) -> Rect {
        let rect = Rect::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        if rect.is_empty() {
            Rect::default()
        } else {
            rect
        }
    }

    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        Rect::new(
            self.left.min(other.left),
            self.top.min(other.top),
            self.right.max(other.right),
            self.bottom.max(other.bottom),
        )
    }

    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(
            self.left + dx,
            self.top + dy,
            self.right + dx,
            self.bottom + dy,
        )
    }

    pub fn inflate(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(
            self.left - dx,
            self.top - dy,
            self.right + dx,
            self.bottom + dy,
        )
    }
}

/// A region stored as a list of non-overlapping rectangles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Region {
    pub rects: Vec<Rect>,
}

impl Region {
    pub fn empty() -> Self {
        Self { rects: Vec::new() }
    }

    pub fn from_rect(rect: Rect) -> Self {
        if rect.is_empty() {
            Self::empty()
        } else {
            Self { rects: vec![rect] }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn bounds(&self) -> Rect {
        self.rects
            .iter()
            .fold(Rect::default(), |acc, rect| acc.union(rect))
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.rects.iter().any(|rect| rect.contains(x, y))
    }

    pub fn intersects_rect(&self, rect: &Rect) -> bool {
        self.rects.iter().any(|r| !r.intersect(rect).is_empty())
    }

    pub fn offset(&mut self, dx: i32, dy: i32) {
        for rect in &mut self.rects {
            *rect = rect.offset(dx, dy);
        }
    }

    pub fn intersect_rect(&self, clip: &Rect) -> Region {
        Region {
            rects: self
                .rects
                .iter()
                .map(|rect| rect.intersect(clip))
                .filter(|rect| !rect.is_empty())
                .collect(),
        }
    }

    pub fn intersect(&self, other: &Region) -> Region {
        let mut rects = Vec::new();
        for a in &self.rects {
            for b in &other.rects {
                let rect = a.intersect(b);
                if !rect.is_empty() {
                    rects.push(rect);
                }
            }
        }
        Region { rects }
    }

    /// Remove `hole` from every rectangle, splitting into up to four bands.
    pub fn subtract_rect(&self, hole: &Rect) -> Region {
        if hole.is_empty() {
            return self.clone();
        }
        let mut rects = Vec::with_capacity(self.rects.len() + 4);
        for rect in &self.rects {
            let overlap = rect.intersect(hole);
            if overlap.is_empty() {
                rects.push(*rect);
                continue;
            }
            if rect.top < overlap.top {
                rects.push(Rect::new(rect.left, rect.top, rect.right, overlap.top));
            }
            if overlap.bottom < rect.bottom {
                rects.push(Rect::new(
                    rect.left,
                    overlap.bottom,
                    rect.right,
                    rect.bottom,
                ));
            }
            if rect.left < overlap.left {
                rects.push(Rect::new(
                    rect.left,
                    overlap.top,
                    overlap.left,
                    overlap.bottom,
                ));
            }
            if overlap.right < rect.right {
                rects.push(Rect::new(
                    overlap.right,
                    overlap.top,
                    rect.right,
                    overlap.bottom,
                ));
            }
        }
        Region { rects }
    }

    pub fn subtract(&self, other: &Region) -> Region {
        let mut result = self.clone();
        for rect in &other.rects {
            result = result.subtract_rect(rect);
        }
        result
    }

    pub fn union(&self, other: &Region) -> Region {
        let mut result = self.subtract(other);
        result.rects.extend(other.rects.iter().copied());
        result
    }

    pub fn union_rect(&self, rect: &Rect) -> Region {
        self.union(&Region::from_rect(*rect))
    }

    pub fn xor(&self, other: &Region) -> Region {
        self.subtract(other).union(&other.subtract(self))
    }

    /// Build a region from horizontal spans `(y, x0, x1)`; adjacent rows with
    /// identical spans are merged into taller rectangles.
    pub fn from_spans(spans: &[(i32, i32, i32)]) -> Region {
        let mut rects: Vec<Rect> = Vec::new();
        for &(y, x0, x1) in spans {
            if x1 <= x0 {
                continue;
            }
            if let Some(last) = rects
                .iter_mut()
                .rev()
                .take(8)
                .find(|r| r.bottom == y && r.left == x0 && r.right == x1)
            {
                last.bottom = y + 1;
                continue;
            }
            rects.push(Rect::new(x0, y, x1, y + 1));
        }
        Region { rects }
    }

    /// `FrameRgn`'s frame: the part of the region within `w` by `h` of
    /// its edge. What is left of the region moved that far each way
    /// (left, right, up and down: the four intersected) is its inside;
    /// the frame is the region without it.
    pub fn frame(&self, w: i32, h: i32) -> Region {
        let (w, h) = (w.abs(), h.abs());
        let moved = |dx: i32, dy: i32| {
            let mut m = self.clone();
            m.offset(dx, dy);
            m
        };
        let inside = moved(-w, 0).intersect(&moved(w, 0)).intersect(&moved(0, -h)).intersect(&moved(0, h));
        self.subtract(&inside)
    }

    /// `CreateRoundRectRgn`'s region: `left`, `top`, `right`, `bottom`
    /// with corners of ellipses `ew` by `eh`, covering the pixels Windows'
    /// does. The region leaves out the rectangle's right column and
    /// bottom row (one more than a rectangle region does), the ellipse
    /// is at most that rectangle's size, and below 2 either way the
    /// region is that rectangle. The corners are an integer ellipse
    /// trace (Alois Zingl's), a row of spans for each of the ellipse's
    /// `eh` rows: the top half the bottom half mirrored, the straight
    /// sides between them one band. Wine builds it the same way to
    /// match Windows' regions pixel for pixel. `CreateEllipticRgn` is
    /// the case of an ellipse the size of the rectangle.
    pub fn round_rect(left: i32, top: i32, right: i32, bottom: i32, ew: i32, eh: i32) -> Region {
        let (left, right) = (left.min(right), left.max(right) - 1);
        let (top, bottom) = (top.min(bottom), top.max(bottom) - 1);
        let ew = (right - left).min(ew.saturating_abs());
        let eh = (bottom - top).min(eh.saturating_abs());
        // (Corners of more rows than a shape has: a plain rectangle.)
        if ew < 2 || eh < 2 || ew > 2 * ROWS_LARGEST || eh > 2 * ROWS_LARGEST {
            return Region::from_rect(Rect::new(left, top, right, bottom));
        }
        // Each ellipse row's inset from the left and right.
        let n = eh as usize;
        let mut inset = vec![0i64; n];
        let (a, b) = (ew as i64 - 1, eh as i64 - 1);
        let (step_x, step_y) = (8 * b * b, 8 * a * a);
        let mut dx = 4 * b * b * (1 - a);
        let mut dy = 4 * a * a * (1 + b % 2);
        let mut err = dx + dy + a * a * (b % 2);
        let (mut x, mut y) = (0i64, (eh / 2) as usize);
        while x <= (ew / 2) as i64 {
            let e2 = 2 * err;
            if e2 >= dx {
                x += 1;
                dx += step_x;
                err += dx;
            }
            if e2 <= dy {
                y += 1;
                dy += step_y;
                err += dy;
                if y < n {
                    inset[y] = x;
                }
            }
        }
        for i in 0..n / 2 {
            inset[i] = inset[n - 1 - i];
        }
        let mut rects = Vec::with_capacity(n);
        for (i, &x) in inset.iter().enumerate() {
            let x = x as i32;
            // The middle row reaches up to the top half's end: the
            // straight sides.
            let (row_top, row_bottom) = match i.cmp(&(n / 2)) {
                std::cmp::Ordering::Less => (top + i as i32, top + i as i32 + 1),
                std::cmp::Ordering::Equal => (top + eh / 2, bottom - eh + i as i32 + 1),
                std::cmp::Ordering::Greater => (bottom - eh + i as i32, bottom - eh + i as i32 + 1),
            };
            let rect = Rect::new(left + x, row_top, right - x, row_bottom);
            if !rect.is_empty() {
                rects.push(rect);
            }
        }
        Region { rects }
    }

    /// The region's rectangles as Windows keeps them (`GetRegionData`):
    /// y-x banded. The region is cut into bands, each a run of rows that
    /// the same columns cover; a band's rectangles all have its top and
    /// bottom, run left to right and neither overlap nor touch (touching
    /// ones are one rectangle), the bands run top to bottom, and two
    /// bands one under the other with the same columns are one band. So
    /// a region has one way to be written, whatever made it: a rectangle
    /// cut in two and put together again is one rectangle.
    pub fn banded(&self) -> Vec<Rect> {
        let mut edges: Vec<i32> = self.rects.iter().filter(|r| !r.is_empty()).flat_map(|r| [r.top, r.bottom]).collect();
        edges.sort_unstable();
        edges.dedup();
        let mut out: Vec<Rect> = Vec::new();
        // Where the previous band's rectangles start in `out`.
        let mut previous: Option<usize> = None;
        let mut spans: Vec<(i32, i32)> = Vec::new();
        for pair in edges.windows(2) {
            let (top, bottom) = (pair[0], pair[1]);
            spans.clear();
            spans.extend(self.rects.iter().filter(|r| !r.is_empty() && r.top <= top && r.bottom >= bottom).map(|r| (r.left, r.right)));
            spans.sort_unstable();
            let mut merged: Vec<(i32, i32)> = Vec::with_capacity(spans.len());
            for &(left, right) in &spans {
                match merged.last_mut() {
                    Some(last) if left <= last.1 => last.1 = last.1.max(right),
                    _ => merged.push((left, right)),
                }
            }
            if merged.is_empty() {
                previous = None;
                continue;
            }
            // The band right above with the same columns grows instead.
            if let Some(start) = previous {
                let above = &out[start..];
                if above[0].bottom == top && above.len() == merged.len() && above.iter().zip(&merged).all(|(r, &(left, right))| r.left == left && r.right == right) {
                    for rect in &mut out[start..] {
                        rect.bottom = bottom;
                    }
                    continue;
                }
            }
            previous = Some(out.len());
            out.extend(merged.iter().map(|&(left, right)| Rect::new(left, top, right, bottom)));
        }
        out
    }

    /// The region in Windows' banded form (see [`Region::banded`]).
    pub fn normalized(&self) -> Region {
        Region { rects: self.banded() }
    }
}

/// A raster surface. Monochrome bitmaps use the same storage with only black
/// and white pixels; `bits_per_pixel` records the format the guest asked for.
#[derive(Clone, Debug)]
pub struct Surface {
    pub width: i32,
    pub height: i32,
    pub bits_per_pixel: u16,
    pub pixels: Vec<Rgb>,
    /// Each pixel's top byte is its alpha (0xAARRGGBB), kept through
    /// drawing: a 32-bit DIB section's or 32-bit bitmap's surface. GDI on
    /// Windows works on such a pixel's whole 32 bits: a pen or brush
    /// colour has alpha 0, so drawing over a pixel sets its alpha to 0
    /// (R2_COPYPEN), keeps it (R2_XORPEN with 0, R2_NOP) or inverts it
    /// (R2_NOT), and a copy from another such surface copies it (#264).
    /// Elsewhere (windows, the screen, 24-bit bitmaps) the top byte is
    /// always 0: [`Surface::put`] and the blits drop it.
    pub alpha: bool,
    /// While a drawing call runs on a DIB section whose pixels do not all
    /// survive a trip through 8 bits a channel: one bit a pixel, set for
    /// each pixel the call wrote ([`Surface::track_drawing`]). The section
    /// is written back by it: a drawn pixel whole, as Windows writes it,
    /// whatever colour it had before; the others keep their bits (#269,
    /// #321). None otherwise.
    pub drawn: Option<Vec<u64>>,
}

/// The most pixels a surface may have: 64 Mi (256 MiB, 8192 by 8192). A
/// bitmap's size is the program's (CreateBitmap, CreateCompatibleBitmap, a
/// DIB's header, a window's size), and a garbage one would otherwise be
/// gigabytes of the bare-metal kernel's heap (#348).
pub const SURFACE_LARGEST: usize = 64 << 20;

/// The rows a shape is made of reach no further than this either side of
/// 0: a million pixels past any screen. An ellipse or a round rectangle
/// of the program's coordinates (±1e9) was 2e9 rows, made as spans or
/// points first (#350); past it, nothing is shown that could be seen.
pub const ROWS_LARGEST: i32 = 1 << 20;

/// Whether a surface of `width` by `height` may be made.
pub fn surface_fits(width: i32, height: i32) -> bool {
    (width.max(0) as usize).checked_mul(height.max(0) as usize).is_some_and(|pixels| pixels <= SURFACE_LARGEST)
}

impl Surface {
    /// A surface of `width` by `height` (black), or None if it is larger
    /// than [`SURFACE_LARGEST`] or OTW's heap cannot give it: the call
    /// fails, as Windows fails it (ERROR_NOT_ENOUGH_MEMORY).
    pub fn try_new(width: i32, height: i32, bits_per_pixel: u16) -> Option<Self> {
        let width = width.max(0);
        let height = height.max(0);
        if !surface_fits(width, height) {
            return None;
        }
        Some(Self {
            width,
            height,
            bits_per_pixel,
            pixels: crate::kernel::sized::filled(0, (width as usize) * (height as usize))?,
            alpha: false,
            drawn: None,
        })
    }

    /// [`Surface::try_new`], or an empty surface (0 by 0) if that one
    /// cannot be made: for the many places that cannot fail, drawing on
    /// it then draws nothing.
    pub fn new(width: i32, height: i32, bits_per_pixel: u16) -> Self {
        Self::try_new(width, height, bits_per_pixel).unwrap_or(Self {
            width: 0,
            height: 0,
            bits_per_pixel,
            pixels: Vec::new(),
            alpha: false,
            drawn: None,
        })
    }

    /// [`Surface::try_new`] with an alpha byte (`with_alpha`).
    pub fn try_with_alpha(width: i32, height: i32) -> Option<Self> {
        Some(Self { alpha: true, ..Self::try_new(width, height, 32)? })
    }

    /// Start noting which pixels are written (each one's bit in
    /// [`Surface::drawn`], all clear to start).
    pub fn track_drawing(&mut self) {
        self.drawn = Some(vec![0; self.pixels.len().div_ceil(64)]);
    }

    /// Note pixels `range` (indices into `pixels`) as written.
    #[inline]
    pub fn mark_drawn(&mut self, range: std::ops::Range<usize>) {
        if let Some(drawn) = &mut self.drawn {
            for index in range {
                if let Some(word) = drawn.get_mut(index / 64) {
                    *word |= 1 << (index % 64);
                }
            }
        }
    }

    /// A surface whose pixels keep their alpha byte (all 0 to start):
    /// a 32-bit DIB section's or bitmap's.
    pub fn with_alpha(width: i32, height: i32) -> Self {
        Self { alpha: true, ..Self::new(width, height, 32) }
    }

    /// The bits of a pixel value this surface keeps: all 32 with an
    /// alpha byte, else the colour's 24.
    #[inline]
    pub fn keep(&self) -> u32 {
        if self.alpha {
            u32::MAX
        } else {
            0xFF_FFFF
        }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    pub fn is_mono(&self) -> bool {
        self.bits_per_pixel == 1
    }

    #[inline]
    pub fn get(&self, x: i32, y: i32) -> Option<Rgb> {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return None;
        }
        Some(self.pixels[(y * self.width + x) as usize])
    }

    #[inline]
    pub fn put(&mut self, x: i32, y: i32, value: Rgb) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let value = if self.bits_per_pixel == 1 {
            mono_of(value)
        } else {
            value & self.keep()
        };
        let index = (y * self.width + x) as usize;
        self.pixels[index] = value;
        if let Some(drawn) = &mut self.drawn {
            drawn[index / 64] |= 1 << (index % 64);
        }
    }

    /// `put` of one value from `x0` to `x1` (half-open) of row `y`, at
    /// once (#1780: a window's background filled pixel by pixel was a
    /// tenth of App Center's paint).
    pub fn put_row(&mut self, y: i32, x0: i32, x1: i32, value: Rgb) {
        let (x0, x1) = (x0.max(0), x1.min(self.width));
        if y < 0 || y >= self.height || x0 >= x1 {
            return;
        }
        let value = if self.bits_per_pixel == 1 { mono_of(value) } else { value & self.keep() };
        let (from, to) = ((y * self.width + x0) as usize, (y * self.width + x1) as usize);
        self.pixels[from..to].fill(value);
        if let Some(drawn) = &mut self.drawn {
            for index in from..to {
                drawn[index / 64] |= 1 << (index % 64);
            }
        }
    }

    /// Resize, keeping the overlapping top-left content.
    pub fn resize(&mut self, width: i32, height: i32, fill: Rgb) {
        let width = width.max(0);
        let height = height.max(0);
        if width == self.width && height == self.height {
            return;
        }
        // (Too large to make: it keeps its size, #348.)
        if !surface_fits(width, height) {
            return;
        }
        let Some(mut pixels) = crate::kernel::sized::filled(fill, (width as usize) * (height as usize)) else { return };
        for y in 0..height.min(self.height) {
            for x in 0..width.min(self.width) {
                pixels[(y * width + x) as usize] = self.pixels[(y * self.width + x) as usize];
            }
        }
        self.width = width;
        self.height = height;
        self.pixels = pixels;
        // (Its pixels moved: no longer known which were drawn.)
        self.drawn = None;
    }
}

/// Monochrome conversion used for colour-to-mono writes: white stays white,
/// everything else becomes black. GDI's colour-to-mono blits compare against
/// the background colour instead; see [`blit`].
fn mono_of(value: Rgb) -> Rgb {
    let r = (value >> 16) & 0xFF;
    let g = (value >> 8) & 0xFF;
    let b = value & 0xFF;
    if r * 30 + g * 59 + b * 11 >= 128 * 100 {
        0xFF_FFFF
    } else {
        0
    }
}

/// Evaluate a ternary raster operation on whole 32-bit pixels (as GDI
/// does on a 32-bit DIB: the alpha byte goes through it too; a surface
/// without alpha drops the top byte in [`Surface::put`]).
#[inline]
pub fn rop3(code: u8, p: u32, s: u32, d: u32) -> u32 {
    match code {
        0x00 => 0,
        0xFF => u32::MAX,
        0xCC => s,
        0xF0 => p,
        0xAA => d,
        0x55 => !d,
        0x33 => !s,
        0x66 => s ^ d,
        0x88 => s & d,
        0xEE => s | d,
        0x5A => p ^ d,
        0xC0 => p & s,
        0x44 => s & !d,
        0xBB => !s | d,
        0x11 => !(s | d),
        0xB8 => ((p ^ d) & s) ^ p,
        0xE2 => ((p ^ d) & s) ^ d,
        _ => {
            let mut result = 0u32;
            for index in 0..8 {
                if code >> index & 1 == 1 {
                    let pm = if index & 4 != 0 { p } else { !p };
                    let sm = if index & 2 != 0 { s } else { !s };
                    let dm = if index & 1 != 0 { d } else { !d };
                    result |= pm & sm & dm;
                }
            }
            result
        }
    }
}

/// Evaluate a binary raster operation (`R2_BLACK` = 1 .. `R2_WHITE` = 16)
/// on whole 32-bit pixels, as [`rop3`].
#[inline]
pub fn rop2(mode: u32, p: u32, d: u32) -> u32 {
    let code = (mode.clamp(1, 16) - 1) as u8;
    let mut result = 0u32;
    for index in 0..4 {
        if code >> index & 1 == 1 {
            let pm = if index & 2 != 0 { p } else { !p };
            let dm = if index & 1 != 0 { d } else { !d };
            result |= pm & dm;
        }
    }
    result
}

pub const R2_COPYPEN: u32 = 13;

/// A GDI brush resolved to pixels.
#[derive(Clone, Debug)]
pub enum Fill {
    Null,
    Solid(Rgb),
    /// An 8x8 (or larger) pattern tiled from the brush origin. Monochrome
    /// patterns are stored with `None` for "background" pixels, which take
    /// the DC background colour, and `Some(rgb)` for foreground pixels.
    Pattern {
        width: i32,
        height: i32,
        pixels: Vec<PatternPixel>,
    },
}

#[derive(Clone, Copy, Debug)]
pub enum PatternPixel {
    Color(Rgb),
    /// Monochrome pattern bit: `true` = 1 (background colour), `false` = 0
    /// (text colour), per Win32 mono-to-colour expansion.
    Mono(bool),
}

/// Colours a monochrome pattern or source expands to.
#[derive(Clone, Copy, Debug)]
pub struct MonoColors {
    /// Colour for 0 bits (the DC text colour).
    pub foreground: Rgb,
    /// Colour for 1 bits (the DC background colour).
    pub background: Rgb,
}

impl Fill {
    pub fn is_null(&self) -> bool {
        matches!(self, Fill::Null)
    }

    #[inline]
    pub fn sample(&self, x: i32, y: i32, origin: (i32, i32), mono: MonoColors) -> Option<Rgb> {
        match self {
            Fill::Null => None,
            Fill::Solid(rgb) => Some(*rgb),
            Fill::Pattern {
                width,
                height,
                pixels,
            } => {
                if *width <= 0 || *height <= 0 {
                    return None;
                }
                let px = (x - origin.0).rem_euclid(*width);
                let py = (y - origin.1).rem_euclid(*height);
                Some(match pixels[(py * width + px) as usize] {
                    PatternPixel::Color(rgb) => rgb,
                    PatternPixel::Mono(true) => mono.background,
                    PatternPixel::Mono(false) => mono.foreground,
                })
            }
        }
    }

    /// Standard hatch brush (`HS_*`) with transparent gaps filled by the
    /// background colour when the DC is opaque.
    pub fn hatch(style: u32, color: Rgb, background: Option<Rgb>) -> Fill {
        let mut pixels = Vec::with_capacity(64);
        for y in 0..8 {
            for x in 0..8 {
                let on = match style {
                    0 => y == 7,               // HS_HORIZONTAL
                    1 => x == 7,               // HS_VERTICAL
                    2 => x == y,               // HS_FDIAGONAL
                    3 => x == 7 - y,           // HS_BDIAGONAL
                    4 => x == 7 || y == 7,     // HS_CROSS
                    _ => x == y || x == 7 - y, // HS_DIAGCROSS
                };
                pixels.push(PatternPixel::Color(if on {
                    color
                } else {
                    background.unwrap_or(0xFF_FFFF)
                }));
            }
        }
        Fill::Pattern {
            width: 8,
            height: 8,
            pixels,
        }
    }
}

/// Raster target: a surface plus a device-space clip region and settings.
pub struct Target<'a> {
    pub surface: &'a mut Surface,
    pub clip: &'a Region,
}

impl Target<'_> {
    #[inline]
    fn visible(&self, x: i32, y: i32) -> bool {
        self.clip.contains(x, y)
    }

    #[inline]
    pub fn plot(&mut self, x: i32, y: i32, color: Rgb, mode: u32) {
        if !self.visible(x, y) {
            return;
        }
        let Some(dest) = self.surface.get(x, y) else {
            return;
        };
        let value = if mode == R2_COPYPEN {
            color
        } else {
            rop2(mode, color, dest)
        };
        self.surface.put(x, y, value);
    }

    /// Fill a device rectangle with a brush through a ROP2 mix mode.
    pub fn fill_rect(
        &mut self,
        rect: Rect,
        fill: &Fill,
        mode: u32,
        origin: (i32, i32),
        mono: MonoColors,
    ) {
        if fill.is_null() {
            return;
        }
        let rect = rect.normalized().intersect(&self.surface.bounds());
        let clip = self.clip.intersect_rect(&rect);
        if let (Fill::Solid(color), R2_COPYPEN) = (fill, mode) {
            // One colour copied: each row of a band at once.
            for band in &clip.rects {
                for y in band.top..band.bottom {
                    self.surface.put_row(y, band.left, band.right, *color);
                }
            }
            return;
        }
        for band in &clip.rects {
            for y in band.top..band.bottom {
                for x in band.left..band.right {
                    if let Some(color) = fill.sample(x, y, origin, mono) {
                        let index = (y * self.surface.width + x) as usize;
                        let dest = self.surface.pixels[index];
                        let value = if mode == R2_COPYPEN {
                            color
                        } else {
                            rop2(mode, color, dest)
                        };
                        self.surface.put(x, y, value);
                    }
                }
            }
        }
    }

    /// `PatBlt`: combine a brush and the destination through a ROP3.
    pub fn pat_blt(
        &mut self,
        rect: Rect,
        fill: &Fill,
        rop: u8,
        origin: (i32, i32),
        mono: MonoColors,
    ) {
        let rect = rect.normalized().intersect(&self.surface.bounds());
        let clip = self.clip.intersect_rect(&rect);
        for band in &clip.rects {
            for y in band.top..band.bottom {
                for x in band.left..band.right {
                    let p = fill.sample(x, y, origin, mono).unwrap_or(0);
                    let index = (y * self.surface.width + x) as usize;
                    let d = self.surface.pixels[index];
                    let value = rop3(rop, p, 0, d);
                    self.surface.put(x, y, value);
                }
            }
        }
    }

    /// Fill horizontal spans `(y, x0, x1)` (half-open) with a brush.
    pub fn fill_spans(
        &mut self,
        spans: &[(i32, i32, i32)],
        fill: &Fill,
        mode: u32,
        origin: (i32, i32),
        mono: MonoColors,
    ) {
        if fill.is_null() {
            return;
        }
        for &(y, x0, x1) in spans {
            for x in x0..x1 {
                if !self.visible(x, y) {
                    continue;
                }
                if let Some(color) = fill.sample(x, y, origin, mono) {
                    self.plot(x, y, color, mode);
                }
            }
        }
    }
}

/// Pen description resolved to device units.
#[derive(Clone, Copy, Debug)]
pub struct Stroke {
    pub color: Rgb,
    pub width: i32,
    /// `PS_SOLID` 0, `PS_DASH` 1, `PS_DOT` 2, `PS_DASHDOT` 3,
    /// `PS_DASHDOTDOT` 4, `PS_NULL` 5, `PS_INSIDEFRAME` 6.
    pub style: u32,
    pub mode: u32,
}

impl Stroke {
    pub fn is_null(&self) -> bool {
        self.style == 5
    }

    fn pattern_on(&self, step: u32) -> bool {
        match self.style {
            1 => step % 24 < 18,
            2 => step % 6 < 3,
            3 => matches!(step % 30, 0..=17 | 21..=26),
            4 => matches!(step % 36, 0..=17 | 21..=23 | 27..=29),
            _ => true,
        }
    }
}

/// The pixels of a one-pixel line from `(x0, y0)` to `(x1, y1)` in the
/// order it is drawn, without its last point as Win32 `LineTo` leaves
/// it out. One pixel a step along the longer axis; where the line
/// passes exactly between two pixels Windows lights the upper one (the
/// left one of a steep line) whichever way the line goes (#1104,
/// measured: caps1104-line `whole1104`, the 361 lines from one pixel to
/// every pixel up to 9 away; the diamond rule of
/// `gdipen::fixed::thin_pixels` between whole pixels).
pub fn line_points(x0: i32, y0: i32, x1: i32, y1: i32, include_last: bool) -> Vec<(i32, i32)> {
    let (dx, dy) = (x1 as i64 - x0 as i64, y1 as i64 - y0 as i64);
    let n = dx.abs().max(dy.abs());
    let count = n.min(1 << 22);
    let mut points = Vec::with_capacity(count as usize + 1);
    // i of n steps along the longer axis: the other coordinate's
    // i * d / n to the nearest pixel, a half down.
    let across = |i: i64, d: i64| (2 * i * d + n - 1).div_euclid(2 * n) as i32;
    for i in 0..count {
        if dx.abs() >= dy.abs() {
            points.push((x0 + (i * dx.signum()) as i32, y0 + across(i, dy)));
        } else {
            points.push((x0 + across(i, dx), y0 + (i * dy.signum()) as i32));
        }
    }
    if include_last && count == n {
        points.push((x1, y1));
    }
    points
}

/// Draw a pen stroke along a line. Wide pens stamp a round nib; pixels are
/// de-duplicated so XOR modes stay reversible.
pub fn stroke_line(
    target: &mut Target<'_>,
    stroke: &Stroke,
    from: (i32, i32),
    to: (i32, i32),
    include_last: bool,
) {
    if stroke.is_null() {
        return;
    }
    let points = line_points(from.0, from.1, to.0, to.1, include_last);
    if stroke.width <= 1 {
        for (step, (x, y)) in points.into_iter().enumerate() {
            if stroke.pattern_on(step as u32) {
                target.plot(x, y, stroke.color, stroke.mode);
            }
        }
        return;
    }
    let nib = nib_offsets(stroke.width);
    let mut seen = std::collections::HashSet::new();
    let mut ends = points;
    if !include_last {
        ends.push(to);
    }
    for (x, y) in ends {
        for (dx, dy) in &nib {
            if seen.insert((x + dx, y + dy)) {
                target.plot(x + dx, y + dy, stroke.color, stroke.mode);
            }
        }
    }
}

/// Offsets covered by a round pen nib of the given width.
pub fn nib_offsets(width: i32) -> Vec<(i32, i32)> {
    let width = width.max(1);
    let r = width as f32 / 2.0;
    let lo = -(width / 2);
    let hi = lo + width;
    let mut offsets = Vec::new();
    for dy in lo..hi {
        for dx in lo..hi {
            let fx = dx as f32 + 0.5 - (lo + hi) as f32 / 2.0;
            let fy = dy as f32 + 0.5 - (lo + hi) as f32 / 2.0;
            if width <= 3 || fx * fx + fy * fy <= r * r + 0.25 {
                offsets.push((dx, dy));
            }
        }
    }
    offsets
}

/// Scanline spans covering a polygon. `winding` selects `WINDING` instead of
/// `ALTERNATE` fill. Spans are half-open and follow GDI's convention of not
/// filling the right and bottom edges (`polypolygon_spans`).
pub fn polygon_spans(points: &[(i32, i32)], winding: bool) -> Vec<(i32, i32, i32)> {
    polypolygon_spans(&[points], winding)
}

/// An edge of a polygon as Windows' region scan walks it.
struct ScanEdge {
    top: (i32, i32),
    /// The last row it is on (its bottom row is left out).
    last: i32,
    dx: i64,
    dy: i64,
    /// Going down (Wine's `ClockWise`).
    down: bool,
    /// Where it crosses the current row.
    x: i32,
}

impl ScanEdge {
    /// Its crossing of row `y`: the top's x moved along by the slope and
    /// rounded up, which is where Wine's integer Bresenham steps land.
    fn at(&self, y: i32) -> i32 {
        let k = (y - self.top.1) as i64 * self.dx;
        (self.top.0 as i64 - (-k).div_euclid(self.dy)) as i32
    }
}

/// The spans `(y, x0, x1)` of polygons as one region, as
/// `CreatePolyPolygonRgn` (and so `Polygon`, `PolyPolygon` and the wide
/// pens' bands: #317) make it on Windows: Wine's region.c
/// (`REGION_CreateEdgeTable`, `scan_convert`), whose results match
/// Windows' in Wine's dlls/gdi32/tests/dib.c hashes.
///
/// A pixel row `y` runs from an edge's top row to the row above its
/// bottom, and an edge crosses it at the edge's x at the integer `y`,
/// rounded up: so a pixel is in if its top-left corner is (left edges in,
/// right edges out). This is not the pixel centre. A 45-degree edge from
/// (0, 0) crosses row 3 at 3, where sampling the centre would give 4.
/// ALTERNATE pairs the crossings left to right; WINDING keeps only the
/// crossings where the count of edges going down less those going up
/// leaves or comes back to zero (Wine's `REGION_computeWAET`). A polygon
/// of four points that is an upright rectangle is that rectangle.
pub fn polypolygon_spans(polygons: &[&[(i32, i32)]], winding: bool) -> Vec<(i32, i32, i32)> {
    let mut spans: Vec<(i32, i32, i32)> = Vec::new();
    if let [p] = polygons {
        let rectangle = (p.len() == 4 || (p.len() == 5 && p[4] == p[0]))
            && ((p[0].1 == p[1].1 && p[1].0 == p[2].0 && p[2].1 == p[3].1 && p[3].0 == p[0].0)
                || (p[0].0 == p[1].0 && p[1].1 == p[2].1 && p[2].0 == p[3].0 && p[3].1 == p[0].1));
        if rectangle {
            let (l, r) = (p[0].0.min(p[2].0), p[0].0.max(p[2].0));
            if r > l {
                for y in p[0].1.min(p[2].1)..p[0].1.max(p[2].1) {
                    spans.push((y, l, r));
                }
            }
            return spans;
        }
    }
    // The edge table: each edge under the row it starts on, a row's in
    // the order they were added, each before any it is not left of.
    let mut edges: Vec<ScanEdge> = Vec::new();
    let mut table: std::collections::BTreeMap<i32, Vec<usize>> = std::collections::BTreeMap::new();
    for polygon in polygons {
        if polygon.len() < 2 {
            continue;
        }
        let mut previous = polygon[polygon.len() - 1];
        for &current in polygon.iter() {
            let (top, bottom, down) = if previous.1 > current.1 { (current, previous, false) } else { (previous, current, true) };
            previous = current;
            if top.1 == bottom.1 {
                continue;
            }
            let edge = ScanEdge { top, last: bottom.1 - 1, dx: (bottom.0 - top.0) as i64, dy: (bottom.1 - top.1) as i64, down, x: top.0 };
            let bucket = table.entry(top.1).or_default();
            let at = bucket.iter().position(|&e| edges[e].x >= edge.x).unwrap_or(bucket.len());
            bucket.insert(at, edges.len());
            edges.push(edge);
        }
    }
    let (Some(&first), Some(end)) = (table.keys().next(), edges.iter().map(|e| e.last + 1).max()) else {
        return spans;
    };
    let push = |spans: &mut Vec<(i32, i32, i32)>, y: i32, x0: i32, x1: i32| {
        if x1 <= x0 {
            return;
        }
        match spans.last_mut() {
            Some(last) if last.0 == y && last.2 >= x0 => last.2 = last.2.max(x1),
            _ => spans.push((y, x0, x1)),
        }
    };
    let mut active: Vec<usize> = Vec::new();
    for y in first..end {
        // New edges join the active ones, each before the first that is
        // not left of it.
        if let Some(bucket) = table.get(&y) {
            for &e in bucket {
                let at = active.iter().position(|&a| edges[a].x >= edges[e].x).unwrap_or(active.len());
                active.insert(at, e);
            }
        }
        if winding {
            // The crossings where the winding count leaves or comes back
            // to zero.
            let (mut inside, mut count) = (true, 0i32);
            let mut start = None;
            for &e in &active {
                count += if edges[e].down { 1 } else { -1 };
                if inside == (count != 0) {
                    inside = !inside;
                    match start.take() {
                        None => start = Some(edges[e].x),
                        Some(x0) => push(&mut spans, y, x0, edges[e].x),
                    }
                }
            }
        } else {
            for pair in active.chunks(2) {
                if let [a, b] = pair {
                    push(&mut spans, y, edges[*a].x, edges[*b].x);
                }
            }
        }
        // On to the next row: edges that end here leave, the rest step,
        // and each moves back before the first edge right of it.
        active.retain(|&e| edges[e].last != y);
        for &e in &active {
            let x = edges[e].at(y + 1);
            edges[e].x = x;
        }
        let order = active.clone();
        for e in order {
            let from = active.iter().position(|&a| a == e).unwrap_or(0);
            if let Some(to) = active[..from].iter().position(|&a| edges[a].x > edges[e].x) {
                active.remove(from);
                active.insert(to, e);
            }
        }
    }
    spans
}

/// Interior spans and outline pixels of an ellipse inscribed in `rect`
/// (exclusive of the right and bottom edges, like Win32 `Ellipse`).
pub fn ellipse_spans(rect: Rect) -> Vec<(i32, i32, i32)> {
    let rect = rect.normalized();
    let mut spans = Vec::new();
    let w = rect.width();
    let h = rect.height();
    if w <= 0 || h <= 0 {
        return spans;
    }
    let a = w as f64 / 2.0;
    let b = h as f64 / 2.0;
    let cx = rect.left as f64 + a;
    let cy = rect.top as f64 + b;
    for y in rect.top.max(-ROWS_LARGEST)..rect.bottom.min(ROWS_LARGEST) {
        let dy = (y as f64 + 0.5 - cy) / b;
        let inside = 1.0 - dy * dy;
        if inside < 0.0 {
            continue;
        }
        let half = a * inside.sqrt();
        let x0 = (cx - half + 0.5).floor() as i32;
        let x1 = (cx + half + 0.5).floor() as i32;
        if x1 > x0 {
            spans.push((y, x0.max(rect.left), x1.min(rect.right)));
        }
    }
    spans
}

/// Outline points of an ellipse inscribed in `rect`, one pixel wide and
/// connected, without duplicates.
pub fn ellipse_outline(rect: Rect) -> Vec<(i32, i32)> {
    let spans = ellipse_spans(rect);
    let mut points = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |p: (i32, i32), points: &mut Vec<(i32, i32)>| {
        if seen.insert(p) {
            points.push(p);
        }
    };
    for (index, &(y, x0, x1)) in spans.iter().enumerate() {
        let prev = if index > 0 {
            Some(spans[index - 1])
        } else {
            None
        };
        let next = spans.get(index + 1).copied();
        // Left edge: cover from this row's start to the neighbour rows' start.
        let mut left_end = x0 + 1;
        let mut right_start = x1 - 1;
        for neighbour in [prev, next].into_iter().flatten() {
            if neighbour.0 != y {
                left_end = left_end.max(neighbour.1);
                right_start = right_start.min(neighbour.2);
            }
        }
        if prev.is_none() || next.is_none() {
            left_end = x1;
            right_start = x0;
        }
        for x in x0..left_end.min(x1) {
            push((x, y), &mut points);
        }
        for x in right_start.max(x0)..x1 {
            push((x, y), &mut points);
        }
    }
    points
}

/// Flood fill from `(x, y)`. With `surface_mode` the fill replaces the
/// connected area whose colour equals `color` (`FLOODFILLSURFACE`); otherwise
/// it spreads until it reaches `color` (`FLOODFILLBORDER`). Returns the spans
/// to paint.
pub fn flood_spans(
    surface: &Surface,
    clip: &Region,
    x: i32,
    y: i32,
    color: Rgb,
    surface_mode: bool,
) -> Vec<(i32, i32, i32)> {
    let inside = |px: i32, py: i32| -> bool {
        if !clip.contains(px, py) {
            return false;
        }
        match surface.get(px, py) {
            Some(value) => {
                if surface_mode {
                    value == color
                } else {
                    value != color
                }
            }
            None => false,
        }
    };
    let mut spans = Vec::new();
    if !inside(x, y) {
        return spans;
    }
    let width = surface.width.max(0) as usize;
    let mut visited = vec![false; width * surface.height.max(0) as usize];
    let mut stack = vec![(x, y)];
    while let Some((sx, sy)) = stack.pop() {
        if visited[(sy as usize) * width + sx as usize] || !inside(sx, sy) {
            continue;
        }
        let mut x0 = sx;
        while x0 > 0 && inside(x0 - 1, sy) && !visited[(sy as usize) * width + (x0 - 1) as usize] {
            x0 -= 1;
        }
        let mut x1 = sx;
        while x1 + 1 < surface.width
            && inside(x1 + 1, sy)
            && !visited[(sy as usize) * width + (x1 + 1) as usize]
        {
            x1 += 1;
        }
        for px in x0..=x1 {
            visited[(sy as usize) * width + px as usize] = true;
        }
        spans.push((sy, x0, x1 + 1));
        for ny in [sy - 1, sy + 1] {
            if ny < 0 || ny >= surface.height {
                continue;
            }
            let mut px = x0;
            while px <= x1 {
                if inside(px, ny) && !visited[(ny as usize) * width + px as usize] {
                    stack.push((px, ny));
                    while px <= x1 && inside(px, ny) {
                        px += 1;
                    }
                }
                px += 1;
            }
        }
    }
    spans
}

/// Parameters of a bit-block transfer between two surfaces.
pub struct BlitParams<'a> {
    pub dest: Rect,
    pub src_x: i32,
    pub src_y: i32,
    pub src_width: i32,
    pub src_height: i32,
    pub rop: u8,
    pub fill: &'a Fill,
    pub origin: (i32, i32),
    /// Destination DC colours used to expand monochrome sources.
    pub dest_colors: MonoColors,
    /// Source DC background colour used for colour-to-mono conversion.
    pub src_background: Rgb,
}

/// How a blit's source pixels fall on its destination pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Stretch {
    /// OTW's own drawing: the nearest source pixel for each destination
    /// pixel, a pixel whose source lies outside its surface left alone.
    #[default]
    Nearest,
    /// As Windows' BitBlt, StretchBlt and StretchDIBits do it (#863; see
    /// [`StretchAxis`]). `mode` is SetStretchBltMode's: BLACKONWHITE (1,
    /// the default) ANDs the source pixels that fall on one destination
    /// pixel, WHITEONBLACK (2) ORs them, COLORONCOLOR (3) keeps the last
    /// of them; HALFTONE (4), which Windows averages, is taken as
    /// COLORONCOLOR. `by_one`: StretchBlt's rule for extents that differ
    /// by one (StretchDIBits has none).
    Gdi { mode: u32, by_one: bool },
    /// TransparentBlt's (Windows, #1035): each destination pixel takes
    /// the source pixel under its centre, `(2j + 1) n / 2m`, growing or
    /// shrinking. Into a mapping that turns it round along either axis
    /// each axis is given by its ends where the mapping puts them, in
    /// sixteenths of a pixel (the lower, the length, and whether it runs
    /// back): pixel `X` takes the source pixel under its top-left
    /// corner, `floor((X - lower) n / length)`; on an axis that runs
    /// back, whose pixels are the rounded corners' one further on,
    /// `n - 1 - floor((X - 1 - lower) n / length)` (Windows, #1045: 3
    /// onto 185.5 back to 184 is 185 and 186, from the source's last and
    /// first pixels; 3 onto 2 across it, from the first two).
    Centre { x: Option<(i64, i64, bool)>, y: Option<(i64, i64, bool)> },
}

/// One axis of a Windows stretch (#863): `n` source pixels from `s0` onto
/// `m` destination pixels, the source surface `size` long.
///
/// Measured on Windows Server 2022 and 2025, 32- and 64-bit
/// (scripts/windows-oracle/blt863.c, run 50361996015; every line of its
/// output follows from this):
///
/// * Growing (`m >= n`): destination pixel `j` takes the source pixel
///   under its centre, `(2j + 1) n / 2m`.
/// * Shrinking: source pixel `k` goes to destination pixel
///   `(2km + n - 1) / 2n` — the nearest to `k m / n`, a half rounded
///   down — and the source pixels that land past the last destination
///   pixel are dropped: 3 to 1 is the first two, 12 to 1 the first
///   seven, 8 to 2 pixels 0-2 and 3-6.
/// * StretchBlt (not StretchDIBits) of a picture whose width and height
///   are both within one of the source's, not reflected either way:
///   pixel for pixel; an axis that grows by one repeats the last source
///   pixel, one that shrinks by one drops it (4 x 4 to 3 x 3 is the
///   first three of the first three rows; to 2 x 3 the rows are 0, 1
///   and 2 together, 3).
/// * A reflected picture (extents of different signs) is walked from its
///   other end, by the same two rules.
/// * A source rectangle that lies partly outside its surface is clipped
///   to it first, and it is the part inside that is reflected, where it
///   lay: to 40, -8 from -1, 4 is `c c b b a a` at 35..41 (33 and 34
///   left alone), not at 33. A destination pixel is painted when the
///   last source pixel that falls on it is inside; those before it that
///   are not are left out of the AND or OR.
#[derive(Clone, Copy, Debug)]
pub struct StretchAxis {
    s0: i64,
    n: i64,
    m: i64,
    reflected: bool,
    inside: (i64, i64),
    by_one: bool,
}

impl StretchAxis {
    pub fn new(s0: i32, n: i32, m: i32, reflected: bool, size: i32, by_one: bool) -> Self {
        let (s0, n, m) = (s0 as i64, n as i64, m as i64);
        StretchAxis { s0, n, m, reflected, inside: (s0.max(0), (s0 + n).min(size as i64)), by_one: by_one && !reflected && (m - n).abs() == 1 }
    }

    /// The steps along the source (`from..to`, each a
    /// [`source`](Self::source)) that fall on destination pixel `j`.
    pub fn steps(&self, j: i32) -> (i64, i64) {
        let (j, n, m) = (j as i64, self.n, self.m);
        if m >= n {
            let k = if self.by_one { j.min(n - 1) } else { (2 * j + 1) * n / (2 * m) };
            (k, k + 1)
        } else if self.by_one {
            (j, j + 1)
        } else {
            // The least k with (2km + n - 1) / 2n >= j.
            let first = |j: i64| (2 * n * j - n + 1 + 2 * m - 1).div_euclid(2 * m).clamp(0, n);
            (first(j), first(j + 1))
        }
    }

    /// The source pixel at step `k`, none outside the surface.
    pub fn source(&self, k: i64) -> Option<i32> {
        let x = self.s0 + k;
        let (from, to) = self.inside;
        if x < from || x >= to {
            None
        } else if self.reflected {
            Some((from + to - 1 - x) as i32)
        } else {
            Some(x as i32)
        }
    }

    /// The source pixels that make destination pixel `j`, in step order;
    /// none when the pixel is left alone.
    pub fn sources(&self, j: i32) -> Option<impl Iterator<Item = i32> + '_> {
        let (from, to) = self.steps(j);
        if to <= from || self.source(to - 1).is_none() {
            return None;
        }
        Some((from..to).filter_map(|k| self.source(k)))
    }

    /// The last of them: COLORONCOLOR's pixel.
    fn last(&self, j: i32) -> Option<i32> {
        let (from, to) = self.steps(j);
        if to <= from {
            return None;
        }
        self.source(to - 1)
    }
}

/// Which pixels of a blit get which raster operation.
#[derive(Clone, Copy)]
pub enum BlitSelect<'a> {
    /// Every pixel the blit's own.
    All,
    /// `MaskBlt`'s: where the monochrome `mask` is 1 (white) the blit's
    /// operation (the foreground one), where it is 0 `background`. The
    /// mask's (`x`, `y`) lies under the destination's top-left corner;
    /// a mask smaller than the blit repeats (as `PlgBlt`'s does).
    Mask { mask: &'a Surface, x: i32, y: i32, background: u8 },
    /// `TransparentBlt`'s: source pixels of this colour left out.
    Transparent(Rgb),
}

/// A mask's bit at (x, y), the mask repeated past its edges: 1 (true)
/// for white.
#[inline]
pub fn mask_bit(mask: &Surface, x: i32, y: i32) -> bool {
    if mask.width <= 0 || mask.height <= 0 {
        return true;
    }
    mask.pixels[(y.rem_euclid(mask.height) * mask.width + x.rem_euclid(mask.width)) as usize] & 0xFF_FFFF != 0
}

/// `AlphaBlend`'s BLENDFUNCTION, the part that chooses the arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blend {
    /// SourceConstantAlpha: the whole source's opacity, 0-255.
    pub constant: u8,
    /// AlphaFormat's AC_SRC_ALPHA: each source pixel has its own alpha,
    /// and its colour is premultiplied by it.
    pub per_pixel: bool,
}

/// `(value * alpha + 127) / 255`: a byte scaled by an opacity, rounded
/// to nearest, as GDI's (and Wine's, which matches Windows') AlphaBlend
/// does.
#[inline]
fn scale(value: u32, alpha: u32) -> u32 {
    (value * alpha + 127) / 255
}

/// One pixel of `AlphaBlend`: the destination `dst` (0x00RRGGBB) with
/// alpha `dst_alpha` under the source `src` with alpha `src_alpha`;
/// the new colour and alpha.
///
/// Without per-pixel alpha each channel (the alpha byte too) is
/// `(src * a + dst * (255 - a) + 127) / 255`, `a` the constant alpha.
/// With it the source is premultiplied: the source's channels and alpha
/// are first scaled by the constant alpha, then each channel is
/// `src + dst * (255 - src_alpha) / 255` (rounded). A source colour
/// larger than its alpha (not premultiplied) stops at 255.
#[inline]
pub fn blend_pixel(dst: Rgb, dst_alpha: u8, src: Rgb, src_alpha: u8, blend: Blend) -> (Rgb, u8) {
    let constant = blend.constant as u32;
    let channel = |shift: u32| -> (u32, u32) { ((dst >> shift) & 0xFF, (src >> shift) & 0xFF) };
    let mut out = 0;
    if blend.per_pixel {
        let alpha = scale(src_alpha as u32, constant);
        for shift in [0, 8, 16] {
            let (d, s) = channel(shift);
            out |= (scale(s, constant) + scale(d, 255 - alpha)).min(255) << shift;
        }
        let a = (alpha + scale(dst_alpha as u32, 255 - alpha)).min(255);
        (out, a as u8)
    } else {
        let mix = |d: u32, s: u32| (s * constant + d * (255 - constant) + 127) / 255;
        for shift in [0, 8, 16] {
            let (d, s) = channel(shift);
            out |= mix(d, s) << shift;
        }
        (out, mix(dst_alpha as u32, src_alpha as u32) as u8)
    }
}

/// `BitBlt`/`StretchBlt` with nearest-neighbour scaling. A `None` source is a
/// pattern-only operation. Negative destination extents mirror the image.
pub fn blit(
    dest_surface: &mut Surface,
    clip: &Region,
    source: Option<&Surface>,
    params: &BlitParams<'_>,
) {
    blit_select(dest_surface, clip, source, params, BlitSelect::All)
}

/// [`blit`] with some pixels given another raster operation, or none.
pub fn blit_select(
    dest_surface: &mut Surface,
    clip: &Region,
    source: Option<&Surface>,
    params: &BlitParams<'_>,
    select: BlitSelect<'_>,
) {
    blit_stretch(dest_surface, clip, source, params, select, Stretch::Nearest)
}

/// [`blit_select`] with the source's pixels falling on the destination's
/// as `stretch` says.
pub fn blit_stretch(
    dest_surface: &mut Surface,
    clip: &Region,
    source: Option<&Surface>,
    params: &BlitParams<'_>,
    select: BlitSelect<'_>,
    stretch: Stretch,
) {
    let BlitParams {
        dest,
        src_x,
        src_y,
        src_width,
        src_height,
        rop,
        fill,
        origin,
        dest_colors,
        src_background,
    } = *params;
    let mirror_x = (dest.width() < 0) != (src_width < 0);
    let mirror_y = (dest.height() < 0) != (src_height < 0);
    let dest_n = dest.normalized();
    let dw = dest_n.width();
    let dh = dest_n.height();
    if dw == 0 || dh == 0 {
        return;
    }
    let (sx0, sw) = if src_width < 0 {
        (src_x + src_width, -src_width)
    } else {
        (src_x, src_width)
    };
    let (sy0, sh) = if src_height < 0 {
        (src_y + src_height, -src_height)
    } else {
        (src_y, src_height)
    };
    let dest_mono = dest_surface.is_mono();
    let region = clip.intersect_rect(&dest_n.intersect(&dest_surface.bounds()));
    // A straight copy between colour surfaces (SRCCOPY, no stretch, no
    // mirror: a program flushing its backing store into its window) goes
    // by rows. Pixel by pixel through the raster operation, a 1080p
    // window's BitBlt took milliseconds, under the process's lock (#176).
    if let Some(src) = source.filter(|src| matches!(select, BlitSelect::All) && rop == 0xCC && !src.is_mono() && !dest_mono && sw == dw && sh == dh && !mirror_x && !mirror_y) {
        let (offset_x, offset_y) = (sx0 - dest_n.left, sy0 - dest_n.top);
        // (Alpha only from a surface with it into one with it.)
        let keep = dest_surface.keep() & src.keep();
        for band in &region.rects {
            // (GDI clips the transfer to the source: no source, no change.)
            let left = band.left.max(-offset_x);
            let right = band.right.min(src.width - offset_x);
            if left >= right {
                continue;
            }
            let n = (right - left) as usize;
            for y in band.top.max(-offset_y)..band.bottom.min(src.height - offset_y) {
                let d = (y * dest_surface.width + left) as usize;
                let s = ((y + offset_y) * src.width + left + offset_x) as usize;
                for (to, from) in dest_surface.pixels[d..d + n].iter_mut().zip(&src.pixels[s..s + n]) {
                    *to = from & keep;
                }
                dest_surface.mark_drawn(d..d + n);
            }
        }
        return;
    }
    let other = match select {
        BlitSelect::Mask { background, .. } => background,
        _ => rop,
    };
    let uses_source = rop_uses_source(rop) || rop_uses_source(other) || matches!(select, BlitSelect::Transparent(_));
    let uses_pattern = rop_uses_pattern(rop) || rop_uses_pattern(other);
    let src_mono = source.map(|src| src.is_mono()).unwrap_or(false);
    // A source pixel as the destination takes it.
    let convert = |raw: u32| -> u32 {
        if src_mono && !dest_mono {
            // Mono to colour: 0 -> text colour, 1 -> background.
            if raw & 0xFF_FFFF == 0xFF_FFFF {
                dest_colors.background
            } else {
                dest_colors.foreground
            }
        } else if !src_mono && dest_mono {
            // Colour to mono: background colour -> 1, else 0.
            if raw & 0xFF_FFFF == src_background & 0xFF_FFFF {
                0xFF_FFFF
            } else {
                0
            }
        } else {
            raw
        }
    };
    // Windows' own mapping (#863), each axis by itself.
    let gdi = match (stretch, source) {
        (Stretch::Gdi { mode, by_one }, Some(src)) if uses_source && sw > 0 && sh > 0 => {
            // (Pixel for pixel only when both extents are within one
            // of the source's: 4 x 4 to 3 x 3, not to 2 x 3.)
            let by_one = by_one && !mirror_x && !mirror_y && (dw - sw).abs() <= 1 && (dh - sh).abs() <= 1;
            Some((StretchAxis::new(sx0, sw, dw, mirror_x, src.width, by_one), StretchAxis::new(sy0, sh, dh, mirror_y, src.height, by_one), mode, src))
        }
        (Stretch::Gdi { .. }, _) if uses_source => return,
        _ => None,
    };
    let centred = match stretch {
        Stretch::Centre { x, y } => Some((x, y)),
        _ => None,
    };
    for band in &region.rects {
        for y in band.top..band.bottom {
            let mut fy = y - dest_n.top;
            let centre = |j: i32, n: i32, m: i32, reflected: bool, ends: Option<(i64, i64, bool)>, start: i32| {
                if let Some((lower, length, back)) = ends.filter(|&(_, length, _)| length > 0) {
                    let at = start + j - i32::from(back);
                    let k = ((16 * at as i64 - lower) * n as i64).div_euclid(length).clamp(0, n as i64 - 1) as i32;
                    return if back { n - 1 - k } else { k };
                }
                let k = ((2 * j as i64 + 1) * n as i64 / (2 * m as i64)) as i32;
                if reflected { n - 1 - k } else { k }
            };
            if mirror_y && gdi.is_none() && centred.is_none() {
                fy = dh - 1 - fy;
            }
            let sy = sy0
                + if let Some((_, ends)) = centred {
                    centre(fy, sh, dh, mirror_y, ends, dest_n.top)
                } else if sh == dh {
                    fy
                } else {
                    ((fy as i64 * sh as i64) / dh as i64) as i32
                };
            for x in band.left..band.right {
                let rop = match select {
                    BlitSelect::Mask { mask, x: mx, y: my, background } if !mask_bit(mask, mx + x - dest_n.left, my + y - dest_n.top) => background,
                    _ => rop,
                };
                let mut fx = x - dest_n.left;
                if mirror_x && gdi.is_none() && centred.is_none() {
                    fx = dw - 1 - fx;
                }
                let s = if let Some((across, down, mode, src)) = &gdi {
                    // The source pixels that fall on this one: ANDed,
                    // ORed, or the last of them.
                    if matches!(mode, 1 | 2) && (sw > dw || sh > dh) {
                        let (Some(columns), Some(rows)) = (across.sources(fx), down.sources(fy)) else { continue };
                        let columns: Vec<i32> = columns.collect();
                        let mut value = None;
                        for row in rows {
                            for column in &columns {
                                let Some(pixel) = src.get(*column, row) else { continue };
                                let pixel = convert(pixel);
                                value = Some(match value {
                                    None => pixel,
                                    Some(v) if *mode == 1 => v & pixel,
                                    Some(v) => v | pixel,
                                });
                            }
                        }
                        let Some(value) = value else { continue };
                        value
                    } else {
                        let (Some(column), Some(row)) = (across.last(fx), down.last(fy)) else { continue };
                        let Some(pixel) = src.get(column, row) else { continue };
                        if matches!(select, BlitSelect::Transparent(key) if pixel & 0xFF_FFFF == key & 0xFF_FFFF) {
                            continue;
                        }
                        convert(pixel)
                    }
                } else if uses_source {
                    let sx = sx0
                        + if let Some((ends, _)) = centred {
                            centre(fx, sw, dw, mirror_x, ends, dest_n.left)
                        } else if sw == dw {
                            fx
                        } else {
                            ((fx as i64 * sw as i64) / dw as i64) as i32
                        };
                    // GDI clips the transfer to the source bitmap: pixels
                    // with no source leave the destination unchanged.
                    let Some(raw) = source.and_then(|src| src.get(sx, sy)) else {
                        continue;
                    };
                    if matches!(select, BlitSelect::Transparent(key) if raw & 0xFF_FFFF == key & 0xFF_FFFF) {
                        continue;
                    }
                    convert(raw)
                } else {
                    0
                };
                let p = if uses_pattern {
                    fill.sample(x, y, origin, dest_colors).unwrap_or(0)
                } else {
                    0
                };
                let index = (y * dest_surface.width + x) as usize;
                let d = dest_surface.pixels[index];
                let value = rop3(rop, p, s, d);
                dest_surface.put(x, y, value);
            }
        }
    }
}

/// `PlgBlt`: the source rectangle `src` (x, y, width, height) onto the
/// parallelogram whose top-left, top-right and bottom-left corners are
/// `corners` (the fourth is B + C - A), a whole source pixel to each
/// destination pixel whose centre it covers. Where `mask` (its (x, y)
/// under the source's top-left; repeated when smaller) is 0 the
/// destination stays; elsewhere it takes the source pixel, a monochrome
/// one in `dest_colors`, for a monochrome destination the source's
/// `src_background` colour white and every other black. Pixels with no
/// source stay as they are, as BitBlt's do.
#[allow(clippy::too_many_arguments)]
pub fn plg_blit(
    dest: &mut Surface,
    clip: &Region,
    corners: [(f64, f64); 3],
    source: &Surface,
    src: (i32, i32, i32, i32),
    mask: Option<(&Surface, i32, i32)>,
    dest_colors: MonoColors,
    src_background: Rgb,
) {
    let (sx, sy, sw, sh) = src;
    if sw == 0 || sh == 0 {
        return;
    }
    let [a, b, c] = corners;
    let (ux, uy, vx, vy) = (b.0 - a.0, b.1 - a.1, c.0 - a.0, c.1 - a.1);
    let det = ux * vy - uy * vx;
    if det == 0.0 {
        return;
    }
    let d = (b.0 + c.0 - a.0, b.1 + c.1 - a.1);
    let xs = [a.0, b.0, c.0, d.0];
    let ys = [a.1, b.1, c.1, d.1];
    let min = |v: &[f64]| v.iter().cloned().fold(f64::MAX, f64::min).floor() as i32;
    let max = |v: &[f64]| v.iter().cloned().fold(f64::MIN, f64::max).ceil() as i32;
    let bounds = Rect::new(min(&xs), min(&ys), max(&xs), max(&ys)).intersect(&dest.bounds());
    let region = clip.intersect_rect(&bounds);
    let (dest_mono, src_mono) = (dest.is_mono(), source.is_mono());
    // An axis that runs right (or down, straight up or down) starts at
    // its edge that is in.
    let (u_forward, v_forward) = (ux > 0.0 || (ux == 0.0 && uy > 0.0), vy > 0.0 || (vy == 0.0 && vx > 0.0));
    let inside = |t: f64, forward: bool| if forward { (0.0..1.0).contains(&t) } else { t > 0.0 && t <= 1.0 };
    // A parallelogram that is a rectangle on the device: each axis by
    // itself, its ends in sixteenths of a pixel, pixel X taking the
    // source pixel under its top-left corner, floor((X - near) n /
    // length), the mirror image of it on an axis that runs back
    // (Windows, #1045: 3 onto 4.5..7.5 is 5, 6 and 7 from 0, 0 and 1;
    // 3 onto 185.5 back to 184 is 184 and 185 from 2 and 0).
    let q = |v: f64| (v * 16.0 + 0.5).floor() as i64;
    let aligned = (uy == 0.0 && vx == 0.0).then(|| ((q(a.0.min(b.0)), (q(b.0) - q(a.0)).abs(), b.0 < a.0), (q(a.1.min(c.1)), (q(c.1) - q(a.1)).abs(), c.1 < a.1)));
    let pick = |p: i32, (near, length, back): (i64, i64, bool), n: i32| -> i32 {
        let k = ((16 * p as i64 - near) * n as i64).div_euclid(length.max(1)).clamp(0, n as i64 - 1) as i32;
        if back { n - 1 - k } else { k }
    };
    for band in &region.rects {
        for y in band.top..band.bottom {
            for x in band.left..band.right {
                // Which pixels: those whose corner is in the
                // parallelogram, its left and top edges in, its right
                // and bottom ones out (Windows, #1035: from 4.5 to 21 is
                // 5..21, from 7.67 to 22.33 8..23, from 185.5 back to
                // 169 169..186).
                let (cx, cy) = (x as f64 - a.0, y as f64 - a.1);
                let cu = (cx * vy - cy * vx) / det;
                let cv = (ux * cy - uy * cx) / det;
                if !inside(cu, u_forward) || !inside(cv, v_forward) {
                    continue;
                }
                // What they take: the source under their centre (a
                // rectangle's: see `aligned`).
                let (col, row) = if let Some((across, down)) = aligned {
                    (pick(x, across, sw.abs()), pick(y, down, sh.abs()))
                } else {
                    let (px, py) = (x as f64 + 0.5 - a.0, y as f64 + 0.5 - a.1);
                    let u = ((px * vy - py * vx) / det).clamp(0.0, 1.0 - 1e-9);
                    let v = ((ux * py - uy * px) / det).clamp(0.0, 1.0 - 1e-9);
                    ((u * sw.abs() as f64).floor() as i32, (v * sh.abs() as f64).floor() as i32)
                };
                // A negative source extent runs the other way.
                let col = if sw < 0 { sw.abs() - 1 - col } else { col };
                let row = if sh < 0 { sh.abs() - 1 - row } else { row };
                if mask.is_some_and(|(m, mx, my)| !mask_bit(m, mx + col, my + row)) {
                    continue;
                }
                let (cx, cy) = (if sw < 0 { sx + sw } else { sx } + col, if sh < 0 { sy + sh } else { sy } + row);
                let Some(raw) = source.get(cx, cy) else {
                    continue;
                };
                let value = if src_mono && !dest_mono {
                    if raw & 0xFF_FFFF == 0xFF_FFFF {
                        dest_colors.background
                    } else {
                        dest_colors.foreground
                    }
                } else if !src_mono && dest_mono {
                    if raw & 0xFF_FFFF == src_background & 0xFF_FFFF {
                        0xFF_FFFF
                    } else {
                        0
                    }
                } else {
                    raw
                };
                dest.put(x, y, value);
            }
        }
    }
}

pub fn rop_uses_source(rop: u8) -> bool {
    ((rop >> 2) ^ rop) & 0x33 != 0
}

pub fn rop_uses_pattern(rop: u8) -> bool {
    ((rop >> 4) ^ rop) & 0x0F != 0
}

// ── Fonts ─────────────────────────────────────────────────────────────────

/// One rasterised face of the built-in proportional font.
pub struct FontFace {
    pub bold: bool,
    /// The System font's face (Wine's, `system_face`), which only the
    /// name "System" takes; every other face stands for any name.
    pub system: bool,
    /// A strike bold of its own (`fixed_face`: Terminal's 8 by 6):
    /// tmWeight 700, never emboldened, no overhang.
    pub heavy: bool,
    pub height: i32,
    pub ascent: i32,
    /// tmAveCharWidth: the face's own average width (a Wine strike's
    /// dfAvgWidth, one more emboldened; the width of "x" for the faces
    /// rendered from DejaVu Sans).
    pub average: i32,
    pub glyphs: Vec<Glyph>,
    /// How many times a face of the font file is stretched along the
    /// page and up it (`stretched_face`); (1, 1) for the file's own.
    pub stretch: (i32, i32),
    /// tmMaxCharWidth where it is not the widest glyph's advance (a bold
    /// stretch's, `stretched_face`); 0 for that.
    pub widest: i32,
    /// An italic raster font's shear (`italic_face`): how far right the
    /// top row of the cell is drawn, each two rows down one less; None
    /// upright.
    pub italic: Option<i32>,
}

#[derive(Clone)]
pub struct Glyph {
    pub advance: i32,
    pub stride: usize,
    pub bits: Vec<u8>,
}

impl FontFace {
    /// The glyph of a byte of the ANSI text OTW holds: Windows-1252's
    /// (32-255), OTW's symbols (`unicode::SYMBOLS`, drawn after them), a
    /// space for the other controls.
    pub fn glyph(&self, byte: u8) -> &Glyph {
        let index = match byte {
            32.. => (byte - 32) as usize,
            _ if crate::win32::unicode::SYMBOL_BYTES.contains(&byte) => GLYPHS + usize::from(byte - crate::win32::unicode::SYMBOL_BYTES.start()),
            _ => 0,
        };
        // (A face without the symbols draws them as spaces.)
        self.glyphs.get(index).unwrap_or(&self.glyphs[0])
    }

    pub fn advance(&self, byte: u8) -> i32 {
        self.glyph(byte).advance
    }

    /// The face's default glyph, what Windows draws a character the font
    /// lacks as (`default_glyph`): after the symbols, where no byte
    /// reaches it (the bytes Windows leaves blank, 0x81 and four more,
    /// draw nothing, #1513). The font file's 0x81 for a face without one.
    pub fn default_glyph(&self) -> &Glyph {
        self.glyphs.get(GLYPHS + crate::win32::unicode::SYMBOLS.len()).unwrap_or_else(|| self.glyph(0x81))
    }

    /// The face with its default glyph as the glyph of byte 0x81, to
    /// draw it with the byte-wise calls (`draw_text`, `inked`).
    pub fn as_default(&self) -> FontFace {
        let mut glyphs = self.glyphs.clone();
        let default = self.default_glyph().clone();
        glyphs[0x81 - 32] = default;
        FontFace { bold: self.bold, system: self.system, heavy: self.heavy, height: self.height, ascent: self.ascent, average: self.average, glyphs, stretch: self.stretch, widest: self.widest, italic: self.italic }
    }

    pub fn text_width(&self, text: &[u8]) -> i32 {
        text.iter().map(|byte| self.advance(*byte)).sum()
    }

    /// tmAveCharWidth, as the font file gives it (#550).
    pub fn average_width(&self) -> i32 {
        self.average.max(1)
    }

    pub fn max_width(&self) -> i32 {
        if self.widest > 0 {
            return self.widest;
        }
        self.glyphs
            .iter()
            .map(|glyph| glyph.advance)
            .max()
            .unwrap_or(1)
    }

    #[inline]
    pub fn pixel(&self, byte: u8, x: i32, y: i32) -> bool {
        let glyph = self.glyph(byte);
        if x < 0 || y < 0 || x >= glyph.advance || y >= self.height {
            return false;
        }
        let row = y as usize * glyph.stride;
        glyph.bits[row + x as usize / 8] & (0x80 >> (x % 8)) != 0
    }

    /// The rows of the cell an underline covers: the one under the
    /// ascent, and in a stretch that row stretched (measured:
    /// scripts/windows-oracle/hfont1255.c round str1269, #1269: MS Sans
    /// Serif's cell of 16 twice is underlined 2 rows deep at 28).
    pub fn underline_rows(&self) -> core::ops::Range<i32> {
        let up = self.stretch.1;
        self.ascent + up..self.ascent + 2 * up
    }

    /// The rows of the cell a strikeout covers: the strike's internal
    /// leading (`internal`, before a stretch: the strike table's) and two
    /// thirds of the ascent below it, stretched as the face is. Measured:
    /// scripts/windows-oracle/hfont1255.c rounds str1269 and ita1476,
    /// #1485: ascent 11, leading 2 (MS Sans Serif and MS Serif 13) is row
    /// 8, 13 and 3 (those 16, the System font) row 9, Courier's 11 and 0
    /// row 7; the same stretched (all 14 cases of the lines, 2 deep at
    /// twice).
    pub fn strikeout_rows(&self, internal: i32) -> core::ops::Range<i32> {
        let up = self.stretch.1;
        let internal = internal.clamp(0, self.ascent / up);
        let row = (internal + (self.ascent / up - internal) * 2 / 3) * up;
        row..row + up
    }

    /// How far right row `y` of the cell is drawn: an italic face's
    /// shear (`italic_face`), 0 upright.
    pub fn slant(&self, y: i32) -> i32 {
        self.italic.map_or(0, |top| top - y / 2)
    }

    /// How far right an italic face draws its underline or strikeout on
    /// row `row`: half the rows of the strike (before a stretch up) from
    /// it to the ascent, the underline under it not at all (measured:
    /// scripts/windows-oracle/hfont1255.c round ita1476, #1476: MS Sans
    /// Serif's strikeout on row 8 of the cell of 13 one right, on row 9
    /// of 16 two, the same stretched twice; Courier's on row 7 of 13 two).
    pub fn line_slant(&self, row: i32) -> i32 {
        let up = self.stretch.1;
        self.italic.map_or(0, |_| ((self.ascent / up - row / up) / 2).max(0))
    }

    /// Whether the italic face drops this pixel of a glyph: an emboldened
    /// face's added column, the bold strike's last, where the shear puts
    /// it on a whole multiple of 8 (round ita1476: MS Sans Serif's bold
    /// italic 'f' of 13 has no pixel at 8 on row 2, 'l' twice up none at
    /// 8 on rows 18 and 19; 36 bold italic glyphs of four faces exact).
    fn drops(&self, byte: u8, x: i32, y: i32) -> bool {
        self.italic.is_some() && self.bold && !self.system && x == self.advance(byte) - 1 && (x + self.slant(y)) % 8 == 0
    }

    /// Whether the glyph of `byte` drawn at 0 inks (x, y) of the cell, an
    /// italic face's sheared (`slant`).
    pub fn inked(&self, byte: u8, x: i32, y: i32) -> bool {
        let source = x - self.slant(y);
        self.pixel(byte, source, y) && !self.drops(byte, source, y)
    }

    /// tmOverhang, in pixels: the shear's top row, and a column for an
    /// emboldened face (round ita1476 and str1269: MS Sans Serif's cell
    /// of 13 bold is 1, italic 6, both 7; twice up 1, 12 and 13; the
    /// System font's, bold of its own, 0 and 7).
    pub fn overhang(&self) -> i32 {
        self.shear_overhang() + i32::from(self.bold && !self.system)
    }

    /// The shear's part of `overhang`: (height - 1) / 2 italic, else 0.
    pub fn shear_overhang(&self) -> i32 {
        self.italic.map_or(0, |_| (self.height - 1) / 2)
    }
}

/// How far right Windows draws the top row of `upright` italic:
/// (height - 1) / 2, one more where the face is a stretch emboldened
/// (round ita1476: MS Sans Serif bold italic twice up from 13 is 13 at
/// the top, 12 italic; at 13 bold italic 6, as italic).
pub fn italic_top(upright: &FontFace) -> i32 {
    let emboldened = upright.bold && !upright.system;
    (upright.height - 1) / 2 + i32::from(emboldened && upright.stretch != (1, 1))
}

/// `face` drawn italic as Windows' GDI draws a raster font asked italic,
/// made once each: each row of the cell sheared right by `top` less half
/// the rows above it (`FontFace::slant`), after any stretch, the widths
/// upright (measured: scripts/windows-oracle/hfont1255.c round ita1476,
/// #1476: 'l', 'H' and 'f' of MS Sans Serif, MS Serif, Courier and the
/// System font at their strikes and stretched 2 to 3 times, italic and
/// bold italic, pixel for pixel; the top row is (tmHeight - 1) / 2 right,
/// a column more for an emboldened stretch).
pub fn italic_face(face: &'static FontFace, top: i32) -> &'static FontFace {
    debug_assert!(face.italic.is_none());
    type Key = (usize, i32);
    static MADE: std::sync::Mutex<Vec<(Key, &'static FontFace)>> = std::sync::Mutex::new(Vec::new());
    let key = (face as *const FontFace as usize, top);
    let mut made = MADE.lock().expect("italic faces");
    if let Some(&(_, done)) = made.iter().find(|(k, _)| *k == key) {
        return done;
    }
    let italic: &'static FontFace = Box::leak(Box::new(FontFace {
        bold: face.bold,
        system: face.system,
        heavy: face.heavy,
        height: face.height,
        ascent: face.ascent,
        average: face.average,
        glyphs: face.glyphs.clone(),
        stretch: face.stretch,
        widest: face.widest,
        italic: Some(top),
    }));
    made.push((key, italic));
    italic
}

/// `face` stretched `along` times along the page and `up` times up it,
/// each pixel a block of `along` by `up`, as Windows' GDI stretches a
/// raster font by whole multiples (measured: scripts/windows-oracle/
/// hfont1255.c round str1269, #1269: every stretch of MS Sans Serif,
/// Courier and the System font, 2 to 4 up, 1 to 3 along, is the strike's
/// ink replicated pixel for pixel, its underline and strikeout too).
/// Emboldened (`bold`, the strike's bold face) after the stretch, a
/// column more each glyph (Windows: 'l' 4 is 5 bold at 13 twice, "Hello"
/// 5 wider), though TEXTMETRIC's average and greatest widths are the
/// bold strike's stretched (12 and 24 of 6 and 12). Made once each.
pub fn stretched_face(face: &'static FontFace, along: i32, up: i32, bold: Option<&'static FontFace>) -> &'static FontFace {
    type Key = (usize, i32, i32, bool);
    static MADE: std::sync::Mutex<Vec<(Key, &'static FontFace)>> = std::sync::Mutex::new(Vec::new());
    let key = (face as *const FontFace as usize, along, up, bold.is_some());
    let mut made = MADE.lock().expect("stretched faces");
    if let Some(&(_, done)) = made.iter().find(|(k, _)| *k == key) {
        return done;
    }
    let extra = i32::from(bold.is_some());
    let glyphs = face
        .glyphs
        .iter()
        .map(|glyph| {
            let advance = glyph.advance * along + extra;
            let stride = (advance as usize).div_ceil(8);
            let mut bits = vec![0u8; stride * (face.height * up) as usize];
            let source = |x: i32, y: i32| x >= 0 && x < glyph.advance * along && glyph.bits[(y / up) as usize * glyph.stride + (x / along) as usize / 8] & (0x80 >> ((x / along) % 8)) != 0;
            for y in 0..face.height * up {
                for x in 0..advance {
                    if source(x, y) || (extra == 1 && source(x - 1, y)) {
                        bits[y as usize * stride + x as usize / 8] |= 0x80 >> (x % 8);
                    }
                }
            }
            Glyph { advance, stride, bits }
        })
        .collect();
    let stretched: &'static FontFace = Box::leak(Box::new(FontFace {
        bold: face.bold || bold.is_some(),
        system: face.system,
        heavy: face.heavy,
        height: face.height * up,
        ascent: face.ascent * up,
        average: bold.unwrap_or(face).average_width() * along,
        glyphs,
        stretch: (along, up),
        widest: bold.map_or(0, |b| b.max_width() * along),
        italic: None,
    }));
    made.push((key, stretched));
    stretched
}

pub mod default_glyph;
pub mod fixed_face;
#[cfg(test)]
mod fill_tests;

static FONT_BLOB: &[u8] = include_bytes!("../../../../binaries/fonts/OTWSANS.FNT");

/// The glyphs a face's font file has: bytes 32-255 of Windows-1252.
const GLYPHS: usize = 224;

/// All faces of the built-in font, parsed once.
pub fn font_faces() -> &'static [FontFace] {
    static FACES: OnceLock<Vec<FontFace>> = OnceLock::new();
    FACES.get_or_init(|| {
        let mut faces = parse_font(FONT_BLOB);
        for face in &mut faces {
            draw_symbols(face);
            draw_underscore(face);
            default_glyph::draw_default(face);
        }
        faces
    })
}

/// A face whose cell is too short for the underscore (DejaVu draws it below
/// the descent, so the 13-pixel cell clips it away) gets the underscore as a
/// line on the underline row, the full width of the glyph.
fn draw_underscore(face: &mut FontFace) {
    let index = (b'_' - 32) as usize;
    let (advance, stride) = (face.glyphs[index].advance, face.glyphs[index].stride);
    if face.glyphs[index].bits.iter().any(|&b| b != 0) || advance == 0 {
        return;
    }
    let row = (face.ascent + 1).min(face.height - 1) as usize;
    let glyph = &mut face.glyphs[index];
    for x in 0..advance as usize {
        glyph.bits[row * stride + x / 8] |= 0x80 >> (x % 8);
    }
}

/// Draw the symbols of `unicode::SYMBOLS` (triangles, crosses, plus signs)
/// as glyphs of their own after the code page's (`FontFace::glyph`): no
/// character of Windows-1252 gives its place up for them (#695).
fn draw_symbols(face: &mut FontFace) {
    let height = face.height.max(8);
    let size = ((height * 2) / 3) | 1; // odd, so shapes have a centre
    let advance = size + 3;
    let top = (face.ascent - size).max(0);
    face.glyphs.truncate(GLYPHS);
    for (index, (unit, _)) in crate::win32::unicode::SYMBOLS.into_iter().enumerate() {
        let stride = (advance as usize).div_ceil(8);
        let mut bits = vec![0u8; stride * height as usize];
        let mut set = |x: i32, y: i32| {
            if x >= 0 && x < advance && y >= 0 && y < height {
                bits[y as usize * stride + x as usize / 8] |= 0x80 >> (x % 8);
            }
        };
        let (left, middle) = (1, size / 2);
        for i in 0..size {
            for j in 0..size {
                let on = match unit {
                    // ▼ and ▲: rows narrowing to a point.
                    0x25BC => i <= size / 2 && j >= i && j < size - i,
                    0x25B2 => i >= size / 2 && j >= size - 1 - i && j <= i,
                    // ▶ and ◀.
                    0x25B6 => j <= size / 2 && i >= j && i < size - j,
                    0x25C0 => j >= size / 2 && i >= size - 1 - j && i <= j,
                    // ●: a disc; ˄ and ˅: small chevrons.
                    0x25CF => (2 * i - (size - 1)).pow(2) + (2 * j - (size - 1)).pow(2) <= size * size,
                    0x02C4 => i >= size / 3 && (j - middle).abs() == i - size / 3,
                    0x02C5 => i <= 2 * size / 3 && (j - middle).abs() == 2 * size / 3 - i,
                    // ✕ (thin), ✖ and ❌ (heavy): two diagonals.
                    0x2715 => i == j || i + j == size - 1,
                    0x2716 | 0x274C => (i - j).abs() <= 1 || (i + j - (size - 1)).abs() <= 1,
                    // ➕ (heavy) and ＋: a cross.
                    _ => {
                        let half = if unit == 0x2795 { 1 } else { 0 };
                        (i - middle).abs() <= half || (j - middle).abs() <= half
                    }
                };
                if on {
                    let row = match unit {
                        0x25BC => top + i + size / 4,
                        0x25B2 => top + i + size / 4 - size / 2,
                        _ => top + i,
                    };
                    set(left + j, row);
                }
            }
        }
        debug_assert_eq!(face.glyphs.len(), GLYPHS + index);
        face.glyphs.push(Glyph { advance, stride, bits });
    }
}

fn parse_font(blob: &[u8]) -> Vec<FontFace> {
    let mut faces = Vec::new();
    if blob.len() < 5 || &blob[..4] != b"OTWF" {
        return faces;
    }
    let count = blob[4] as usize;
    let mut offset = 5;
    for _ in 0..count {
        if offset + 5 > blob.len() {
            break;
        }
        let bold = blob[offset] != 0;
        let height = blob[offset + 1] as i32;
        let ascent = blob[offset + 2] as i32;
        let system = blob[offset + 3] == 1;
        let average = blob[offset + 4] as i32;
        offset += 5;
        let mut glyphs = Vec::with_capacity(224);
        for _ in 32..=255 {
            let advance = blob[offset] as i32;
            offset += 1;
            let stride = (advance as usize).div_ceil(8);
            let size = stride * height as usize;
            let bits = blob[offset..offset + size].to_vec();
            offset += size;
            glyphs.push(Glyph {
                advance,
                stride,
                bits,
            });
        }
        faces.push(FontFace {
            bold,
            system,
            heavy: false,
            height,
            ascent,
            average,
            glyphs,
            stretch: (1, 1),
            widest: 0,
            italic: None,
        });
    }
    faces
}

/// Choose the face closest to a requested cell height and weight. The
/// 13-, 16- and 20-pixel faces are Wine's MS Sans Serif 8, 10 and 12
/// (regular, and emboldened as GDI does a raster font), with the advance
/// widths of Windows' (#544, #550); the others are rendered from DejaVu
/// Sans (scripts/build-font.py).
pub fn pick_face(height: i32, bold: bool) -> &'static FontFace {
    let faces = font_faces();
    let height = height.max(1);
    faces
        .iter()
        .filter(|face| face.bold == bold && !face.system)
        .min_by_key(|face| (face.height - height).abs() * 4 + i32::from(face.height > height))
        .unwrap_or(&faces[0])
}

/// The System font's face: Wine's System (vgasys.fon), 16 pixels and
/// bold, with the widths of Windows' System font at 96 dpi (dialog base
/// units 8 x 16, what GetDialogBaseUnits gives, #545).
pub fn system_face() -> &'static FontFace {
    let faces = font_faces();
    faces.iter().find(|face| face.system).unwrap_or_else(|| pick_face(16, true))
}

/// Draw text with its top-left cell corner at `(x, y)`. Returns the advance.
pub fn draw_text(
    target: &mut Target<'_>,
    face: &FontFace,
    x: i32,
    y: i32,
    text: &[u8],
    color: Rgb,
    underline: bool,
) -> i32 {
    let mut pen_x = x;
    for &byte in text {
        let glyph = face.glyph(byte);
        // (An italic face's rows sheared right, `FontFace::inked`.)
        for gy in 0..face.height {
            let slant = face.slant(gy);
            for gx in 0..glyph.advance {
                if face.inked(byte, gx + slant, gy) {
                    target.plot(pen_x + gx + slant, y + gy, color, R2_COPYPEN);
                }
            }
        }
        if face.bold && byte != b' ' {
            // Built-in bold faces are already emboldened.
        }
        pen_x += glyph.advance;
    }
    for uy in face.underline_rows().filter(|_| underline) {
        for px in x..pen_x {
            target.plot(px, y + uy, color, R2_COPYPEN);
        }
    }
    pen_x - x
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn shapes_of_a_billion_pixels_are_made_of_no_more_rows_than_may_be_seen() {
        // #350: CreateEllipticRgn, CreateRoundRectRgn, Ellipse and
        // RoundRect at ±1e9 were 2e9 rows of spans or points.
        let big = Rect::new(-1_000_000_000, -1_000_000_000, 1_000_000_000, 1_000_000_000);
        let spans = ellipse_spans(big);
        assert!(spans.len() <= 2 * ROWS_LARGEST as usize, "{}", spans.len());
        assert!(spans.iter().any(|&(y, x0, x1)| y == 0 && x0 < -900_000_000 && x1 > 900_000_000));
        let round = Region::round_rect(big.left, big.top, big.right, big.bottom, 2_000_000_000, 2_000_000_000);
        assert_eq!(round.rects.len(), 1);
        let quadrant = crate::win32::gdipen::ellipse_first_quadrant(2_000_000_000, 2_000_000_000);
        assert!(quadrant.len() <= 4 * ROWS_LARGEST as usize, "{}", quadrant.len());
        // Small ones are as before.
        assert_eq!(ellipse_spans(Rect::new(0, 0, 4, 4)).len(), 4);
        assert!(Region::round_rect(0, 0, 10, 10, 4, 4).rects.len() > 1);
    }

    #[test]
    fn a_straight_copy_by_rows_matches_the_raster_operation() {
        // SRCCOPY between colour surfaces goes by rows (#176): what it
        // draws is what the pixel-by-pixel path draws (here through
        // SRCAND over white, which comes to the same), inside the clip,
        // only where there is source, without the alpha byte.
        let mut source = Surface::new(5, 4, 32);
        for (i, p) in source.pixels.iter_mut().enumerate() {
            *p = 0xAB00_0000 | (i as u32 * 0x010203);
        }
        let clip = Region::from_rect(Rect::new(0, 0, 7, 6)).subtract_rect(&Rect::new(3, 2, 4, 3));
        let draw = |rop: u8| {
            let mut dest = Surface::new(8, 6, 24);
            dest.pixels.fill(0xFF_FFFF);
            let params = BlitParams {
                // (2, 1)-(8, 6) from source (1, -1): its left column and
                // top row, and what lies past its right edge, have none.
                dest: Rect::new(2, 1, 8, 6),
                src_x: 1,
                src_y: -1,
                src_width: 6,
                src_height: 5,
                rop,
                fill: &Fill::Null,
                origin: (0, 0),
                dest_colors: MonoColors { foreground: 0, background: 0xFF_FFFF },
                src_background: 0xFF_FFFF,
            };
            blit(&mut dest, &clip, Some(&source), &params);
            dest.pixels
        };
        let copied = draw(0xCC);
        assert_eq!(copied, draw(0x88));
        assert_eq!(copied[2 * 8 + 2], source.pixels[1] & 0xFF_FFFF, "source (1, 0) at (2, 2)");
        assert_eq!(copied[8 + 2], 0xFF_FFFF, "no source row above");
        assert_eq!(copied[2 * 8 + 3], 0xFF_FFFF, "the clip's hole");
        assert_eq!(copied[2 * 8 + 7], 0xFF_FFFF, "outside the clip");
    }

    #[test]
    fn rop3_matches_named_codes() {
        assert_eq!(rop3(0xCC, 1, 0x123456, 9), 0x123456);
        assert_eq!(rop3(0x66, 0, 0x0F0F0F, 0xFFFFFF), 0xF0F0F0);
        // Generic path agrees with a fast path.
        let generic = {
            let code = 0x88u8;
            let mut result = 0u32;
            for index in 0..8 {
                if code >> index & 1 == 1 {
                    let pm = if index & 4 != 0 { 7 } else { !7u32 };
                    let sm = if index & 2 != 0 { 0xAB } else { !0xABu32 };
                    let dm = if index & 1 != 0 { 0x0F } else { !0x0Fu32 };
                    result |= pm & sm & dm;
                }
            }
            result
        };
        assert_eq!(generic, rop3(0x88, 7, 0xAB, 0x0F));
    }

    #[test]
    fn rop2_copy_and_xor() {
        assert_eq!(rop2(R2_COPYPEN, 0x123456, 0), 0x123456);
        assert_eq!(rop2(7, 0xFFFFFF, 0x00FF00), 0xFF00FF);
        assert_eq!(rop2(6, 0, 0x00FF00) & 0xFF_FFFF, 0xFF00FF);
    }

    /// GDI's raster operations work on a 32-bit pixel's whole value, the
    /// alpha byte too (Wine's do_rop_32, whose results its tests compare
    /// with Windows' on a 32-bit DIB filled with 0xCC): a pen or brush
    /// colour has alpha 0 (#264).
    #[test]
    fn raster_operations_take_the_alpha_byte_along() {
        let d = 0xCC33_4455;
        assert_eq!(rop2(R2_COPYPEN, 0x0011_2233, d), 0x0011_2233, "copy: alpha 0");
        assert_eq!(rop2(6, 0, d), 0x33CC_BBAA, "R2_NOT inverts it");
        assert_eq!(rop2(7, 0x00FF_FFFF, d), 0xCCCC_BBAA, "R2_XORPEN keeps it");
        assert_eq!(rop2(16, 0x0012_3456, d), 0xFFFF_FFFF, "R2_WHITE: all ones");
        assert_eq!(rop2(9, 0x00FF_FFFF, d), 0x0033_4455, "R2_MASKPEN clears it");
        assert_eq!(rop2(15, 0, d), d, "R2_MERGEPEN keeps it");
        assert_eq!(rop3(0xCC, 0, 0x8011_2233, d), 0x8011_2233, "SRCCOPY copies the source's");
        assert_eq!(rop3(0x55, 0, 0, d), 0x33CC_BBAA, "DSTINVERT");
        assert_eq!(rop3(0xF0, 0x0011_2233, 0, d), 0x0011_2233, "PATCOPY: alpha 0");
        assert_eq!(rop3(0x88, 0, 0x80FF_FFFF, d), 0x8033_4455, "SRCAND");
        assert_eq!(rop3(0x33, 0, 0x8000_0000, d), 0x7FFF_FFFF, "NOTSRCCOPY");
        assert_eq!(rop3(0x00, 0, 0, d), 0, "BLACKNESS");
        assert_eq!(rop3(0xFF, 0, 0, d), u32::MAX, "WHITENESS");
        // The generic path too.
        assert_eq!(rop3(0x1D, 0, 0x8000_0000, d) >> 24, rop3(0x1D, 0, 0x80, d >> 24) & 0xFF, "each byte alike");
    }

    /// A surface with alpha keeps a pixel's top byte; one without drops it.
    #[test]
    fn only_a_surface_with_alpha_keeps_the_top_byte() {
        let mut plain = Surface::new(1, 1, 24);
        plain.put(0, 0, 0x8012_3456);
        assert_eq!(plain.pixels[0], 0x12_3456);
        let mut argb = Surface::with_alpha(1, 1);
        argb.put(0, 0, 0x8012_3456);
        assert_eq!(argb.pixels[0], 0x8012_3456);
        assert_eq!((argb.bits_per_pixel, argb.keep(), plain.keep()), (32, u32::MAX, 0xFF_FFFF));
    }

    /// Drawing on a surface with alpha: the pixels drawn take the
    /// operation's alpha, the others keep theirs (#264).
    #[test]
    fn a_fill_sets_the_alpha_of_the_pixels_it_draws_and_no_other() {
        let mut surface = Surface::with_alpha(4, 1);
        surface.pixels.fill(0xFF11_2233);
        let clip = Region::from_rect(surface.bounds());
        let mono = MonoColors { foreground: 0, background: 0xFF_FFFF };
        let mut target = Target { surface: &mut surface, clip: &clip };
        target.fill_rect(Rect::new(0, 0, 1, 1), &Fill::Solid(0x00_00FF), R2_COPYPEN, (0, 0), mono);
        target.fill_rect(Rect::new(1, 0, 2, 1), &Fill::Solid(0), 6, (0, 0), mono);
        target.pat_blt(Rect::new(2, 0, 3, 1), &Fill::Solid(0xFF_FFFF), 0x5A, (0, 0), mono);
        assert_eq!(surface.pixels, [0x0000_00FF, 0x00EE_DDCC, 0xFFEE_DDCC, 0xFF11_2233]);
    }

    /// The row copy (SRCCOPY, no stretch) copies alpha from a surface
    /// with it into one with it, and into a window's surface without.
    #[test]
    fn a_straight_copy_takes_alpha_only_between_surfaces_with_it() {
        let mut source = Surface::with_alpha(2, 1);
        source.pixels.copy_from_slice(&[0x8011_2233, 0x0044_5566]);
        let params = BlitParams {
            dest: Rect::new(0, 0, 2, 1),
            src_x: 0,
            src_y: 0,
            src_width: 2,
            src_height: 1,
            rop: 0xCC,
            fill: &Fill::Null,
            origin: (0, 0),
            dest_colors: MonoColors { foreground: 0, background: 0xFF_FFFF },
            src_background: 0xFF_FFFF,
        };
        let mut argb = Surface::with_alpha(2, 1);
        argb.pixels.fill(0xFFFF_FFFF);
        blit(&mut argb, &Region::from_rect(Rect::new(0, 0, 8, 8)), Some(&source), &params);
        assert_eq!(argb.pixels, [0x8011_2233, 0x0044_5566]);
        let mut window = Surface::new(2, 1, 32);
        blit(&mut window, &Region::from_rect(Rect::new(0, 0, 8, 8)), Some(&source), &params);
        assert_eq!(window.pixels, [0x11_2233, 0x44_5566]);
        // Stretched (pixel by pixel): the same.
        let mut wide = Surface::with_alpha(4, 1);
        blit(&mut wide, &Region::from_rect(Rect::new(0, 0, 8, 8)), Some(&source), &BlitParams { dest: Rect::new(0, 0, 4, 1), ..params });
        assert_eq!(wide.pixels, [0x8011_2233, 0x8011_2233, 0x0044_5566, 0x0044_5566]);
        // From a surface without alpha: alpha 0.
        let mut plain = Surface::new(2, 1, 24);
        plain.pixels.fill(0x12_3456);
        blit(&mut argb, &Region::from_rect(Rect::new(0, 0, 8, 8)), Some(&plain), &params);
        assert_eq!(argb.pixels, [0x12_3456, 0x12_3456]);
    }

    fn covers(region: &Region, width: i32, height: i32) -> Vec<String> {
        (0..height).map(|y| (0..width).map(|x| if region.contains(x, y) { '#' } else { '.' }).collect()).collect()
    }

    #[test]
    fn an_elliptic_region_covers_windows_pixels() {
        // CreateEllipticRgn(0, 0, 10, 10): 9 by 9 (the right column and
        // bottom row left out), Wine's trace of Windows' shape.
        let ellipse = Region::round_rect(0, 0, 10, 10, 10, 10);
        assert_eq!(
            covers(&ellipse, 10, 10),
            ["...###....", ".#######..", ".#######..", "#########.", "#########.", "#########.", ".#######..", ".#######..", "...###....", ".........."]
        );
        assert_eq!(ellipse.rects.len(), 9, "a band per row");
    }

    #[test]
    fn a_round_rect_region_has_straight_sides_between_its_corners() {
        let round = Region::round_rect(0, 0, 20, 12, 8, 6);
        assert_eq!(
            round.rects,
            [
                Rect::new(2, 0, 17, 1),
                Rect::new(1, 1, 18, 2),
                Rect::new(0, 2, 19, 3),
                Rect::new(0, 3, 19, 9),
                Rect::new(1, 9, 18, 10),
                Rect::new(2, 10, 17, 11),
            ]
        );
        // Corners at most the rectangle; swapped corners and negative
        // ellipse sizes are the same region.
        assert_eq!(Region::round_rect(20, 12, 0, 0, -8, -6), round);
        assert_eq!(Region::round_rect(0, 0, 10, 10, 50, 50), Region::round_rect(0, 0, 10, 10, 10, 10));
        // Under 2 either way: the rectangle less its right column and bottom row.
        assert_eq!(Region::round_rect(0, 0, 10, 10, 1, 8).rects, [Rect::new(0, 0, 9, 9)]);
    }

    #[test]
    fn a_frame_is_the_region_less_what_lies_within_w_by_h_of_its_edge() {
        // An L: its frame follows the inner corner too.
        let l = Region::from_rect(Rect::new(0, 0, 7, 3)).union_rect(&Rect::new(0, 3, 3, 7));
        let frame = l.frame(1, 1);
        assert_eq!(covers(&frame, 7, 7), ["#######", "#.....#", "#..####", "#.#....", "#.#....", "#.#....", "###...."]);
        // Width and height apart; signs do not matter.
        let rect = Region::from_rect(Rect::new(0, 0, 8, 5));
        assert_eq!(covers(&rect.frame(-2, 1), 8, 5), ["########", "##....##", "##....##", "##....##", "########"]);
        // Thicker than the region: all of it.
        assert_eq!(covers(&rect.frame(5, 5), 8, 5), covers(&rect, 8, 5));
    }

    fn params(dest: Rect, sw: i32, sh: i32, rop: u8) -> BlitParams<'static> {
        BlitParams {
            dest,
            src_x: 0,
            src_y: 0,
            src_width: sw,
            src_height: sh,
            rop,
            fill: &Fill::Null,
            origin: (0, 0),
            dest_colors: MonoColors { foreground: 0, background: 0xFF_FFFF },
            src_background: 0xFF_FFFF,
        }
    }

    fn mono_rows(rows: &[&str]) -> Surface {
        let mut s = Surface::new(rows[0].len() as i32, rows.len() as i32, 1);
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.chars().enumerate() {
                s.put(x as i32, y as i32, if c == '1' { 0xFF_FFFF } else { 0 });
            }
        }
        s
    }

    #[test]
    fn a_masked_blit_picks_the_operation_by_the_masks_bit_repeating_the_mask() {
        let mut source = Surface::new(5, 1, 24);
        source.pixels.fill(0x00FF00);
        let mask = mono_rows(&["110"]);
        let mut dest = Surface::new(5, 1, 24);
        dest.pixels.fill(0x123456);
        let clip = Region::from_rect(dest.bounds());
        // Foreground SRCCOPY, background DSTINVERT.
        let select = BlitSelect::Mask { mask: &mask, x: 0, y: 0, background: 0x55 };
        blit_select(&mut dest, &clip, Some(&source), &params(Rect::new(0, 0, 5, 1), 5, 1, 0xCC), select);
        assert_eq!(dest.pixels, [0x00FF00, 0x00FF00, 0xEDCBA9, 0x00FF00, 0x00FF00]);
        assert!(!mask_bit(&mask, -1, 0) && mask_bit(&mask, 3, 7), "repeated both ways");
    }

    #[test]
    fn a_transparent_blit_compares_colours_without_the_alpha_byte() {
        // A 32-bit DIB's 0xFFFFFFFF is white for TransparentBlt (Wine's
        // test of Windows).
        let mut source = Surface::new(2, 1, 32);
        source.pixels = vec![0xFFFF_FFFF, 0x0000_00FF];
        let mut dest = Surface::new(4, 1, 24);
        dest.pixels.fill(0x123456);
        let clip = Region::from_rect(dest.bounds());
        blit_select(&mut dest, &clip, Some(&source), &params(Rect::new(0, 0, 4, 1), 2, 1, 0xCC), BlitSelect::Transparent(0xFF_FFFF));
        assert_eq!(dest.pixels, [0x123456, 0x123456, 0x0000FF, 0x0000FF]);
    }

    #[test]
    fn a_parallelogram_blit_onto_a_rectangle_draws_what_a_stretch_does() {
        let mut source = Surface::new(3, 2, 24);
        for (i, p) in source.pixels.iter_mut().enumerate() {
            *p = 0x10 * (i as u32 + 1);
        }
        let colours = MonoColors { foreground: 0, background: 0xFF_FFFF };
        let clip = Region::from_rect(Rect::new(0, 0, 8, 8)).subtract_rect(&Rect::new(4, 3, 5, 4));
        let mut plg = Surface::new(8, 8, 24);
        plg_blit(&mut plg, &clip, [(1.0, 1.0), (7.0, 1.0), (1.0, 5.0)], &source, (0, 0, 3, 2), None, colours, 0xFF_FFFF);
        let mut stretched = Surface::new(8, 8, 24);
        blit(&mut stretched, &clip, Some(&source), &params(Rect::new(1, 1, 7, 5), 3, 2, 0xCC));
        assert_eq!(plg.pixels, stretched.pixels);
        // A mask aligned with the source, repeated: only its 1s copied.
        let mask = mono_rows(&["10"]);
        let mut masked = Surface::new(3, 1, 24);
        plg_blit(&mut masked, &Region::from_rect(Rect::new(0, 0, 3, 1)), [(0.0, 0.0), (3.0, 0.0), (0.0, 1.0)], &source, (0, 0, 3, 1), Some((&mask, 0, 0)), colours, 0xFF_FFFF);
        assert_eq!(masked.pixels, [0x10, 0, 0x30]);
        // A flat parallelogram draws nothing.
        let mut flat = Surface::new(3, 3, 24);
        plg_blit(&mut flat, &Region::from_rect(Rect::new(0, 0, 3, 3)), [(0.0, 0.0), (3.0, 0.0), (3.0, 0.0)], &source, (0, 0, 3, 2), None, colours, 0xFF_FFFF);
        assert!(flat.pixels.iter().all(|&p| p == 0));
    }

    #[test]
    fn region_subtraction_splits_bands() {
        let region =
            Region::from_rect(Rect::new(0, 0, 10, 10)).subtract_rect(&Rect::new(2, 2, 8, 8));
        let area: i32 = region.rects.iter().map(|r| r.width() * r.height()).sum();
        assert_eq!(area, 100 - 36);
        assert!(!region.contains(5, 5));
        assert!(region.contains(1, 5));
    }

    /// #695: the font's 0x80-0x9F are Windows-1252's (the euro at 0x80,
    /// the ellipsis at 0x85, Š at 0x8A), each with ink, and OTW's own
    /// symbols are glyphs of their own at their control bytes: ▼ and ▲
    /// are triangles, not the euro and a box.
    #[test]
    fn every_face_has_windows_1252_and_the_symbols_apart() {
        use crate::win32::unicode::SYMBOLS;
        let lit = |face: &FontFace, byte: u8| (0..face.height).flat_map(|y| (0..face.advance(byte)).map(move |x| (x, y))).filter(|&(x, y)| face.pixel(byte, x, y)).count();
        let rows = |face: &FontFace, byte: u8| (0..face.height).map(|y| (0..face.advance(byte)).filter(|&x| face.pixel(byte, x, y)).count()).collect::<Vec<_>>();
        for face in font_faces() {
            for byte in [0x80, 0x82, 0x84, 0x85, 0x86, 0x8A, 0x8C, 0x91, 0x93, 0x96, 0x99, 0x9A, 0x9F] {
                assert!(lit(face, byte) > 0, "{}-pixel face: {byte:#x} has ink", face.height);
            }
            // The ellipsis is narrower than three full stops' worth of
            // nothing: a glyph of the font's, not an empty one.
            assert!(face.advance(0x85) >= face.advance(b'.'));
            let (down, up) = (SYMBOLS[0].1, SYMBOLS[1].1);
            assert_eq!((SYMBOLS[0].0, SYMBOLS[1].0), (0x25BC, 0x25B2));
            let (down_rows, up_rows) = (rows(face, down), rows(face, up));
            let inked = |r: &Vec<usize>| r.iter().copied().filter(|&n| n > 0).collect::<Vec<_>>();
            let (d, u) = (inked(&down_rows), inked(&up_rows));
            assert!(d.len() > 2 && d.windows(2).all(|w| w[0] >= w[1]) && d[0] > d[d.len() - 1], "{}: ▼ narrows downwards: {down_rows:?}", face.height);
            assert!(u.windows(2).all(|w| w[0] <= w[1]) && u[0] < u[u.len() - 1], "{}: ▲ widens downwards: {up_rows:?}", face.height);
            assert_ne!(rows(face, 0x80), down_rows, "the euro is not ▼");
            for (_, byte) in SYMBOLS {
                assert!(lit(face, byte) > 0 && !(0x80..=0xFF).contains(&byte), "{byte:#x}");
            }
            // Other controls draw nothing.
            assert_eq!(lit(face, 0x01), 0);
        }
    }

    #[test]
    fn every_face_leaves_ink_in_the_cell_for_each_printable_ascii_character() {
        for face in font_faces() {
            for byte in 0x21u8..=0x7E {
                let advance = face.advance(byte);
                let lit = (0..face.height)
                    .flat_map(|y| (0..advance).map(move |x| (x, y)))
                    .filter(|&(x, y)| face.pixel(byte, x, y))
                    .count();
                assert!(
                    lit > 0,
                    "{:?} is blank in the {}px {} face",
                    byte as char,
                    face.height,
                    if face.bold { "bold" } else { "regular" }
                );
            }
        }
    }

    /// #622: the shell's 12-pixel text (the 11-pixel face) drew "W" with
    /// its right half missing, ink ending three columns short of its
    /// advance, so "Win+V" read "W in+V". A letter drawn the same either
    /// side (A, H, M, O, V, W, X and their small forms) has about as much
    /// room either side of its ink in every face.
    #[test]
    fn every_face_draws_symmetric_letters_across_their_advance() {
        let ink = |face: &FontFace, byte: u8| {
            let columns: Vec<i32> = (0..face.advance(byte)).filter(|&x| (0..face.height).any(|y| face.pixel(byte, x, y))).collect();
            (columns[0], face.advance(byte) - 1 - columns[columns.len() - 1])
        };
        for face in font_faces() {
            for &byte in b"AHMOVWXmovwx" {
                let (left, right) = ink(face, byte);
                assert!(
                    (left - right).abs() <= 2 && right <= 1 + face.height / 10,
                    "{:?} in the {}px {} face: {left} blank columns before its ink, {right} after",
                    byte as char,
                    face.height,
                    if face.bold { "bold" } else { "regular" }
                );
            }
        }
        // The panel's 12-pixel text: "W" fills its nine-pixel cell, so
        // "Win" is as wide as its glyphs with no gap after the W.
        let face = pick_face(12, false);
        assert_eq!(face.height, 11);
        assert_eq!(ink(face, b'W'), (0, 0));
        assert_eq!(face.text_width(b"Win"), face.advance(b'W') + face.advance(b'i') + face.advance(b'n'));
    }

    #[test]
    fn the_ui_font_draws_the_underscore_below_the_baseline_across_its_advance() {
        for face in font_faces() {
            let advance = face.advance(b'_');
            assert!(advance > 0);
            let full = (face.ascent..face.height).any(|row| (0..advance).all(|x| face.pixel(b'_', x, row)));
            assert!(full, "{}px bold={} system={}", face.height, face.bold, face.system);
        }
    }

    /// #544: OTW's face for MS Sans Serif 8 (Wine's) has the widths of
    /// Windows' MS Sans Serif 8 at 96 dpi: a cell of 13 pixels with an
    /// ascent of 11, an average width (tmAveCharWidth, "x") of 5, and
    /// "A-Za-z" 323 pixels wide, so dialog base units of 6 x 13. Its bold
    /// is emboldened as GDI does a raster font: a pixel wider a glyph.
    #[test]
    fn the_ms_sans_serif_face_has_windows_widths() {
        let regular = pick_face(13, false);
        let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
        assert_eq!((regular.height, regular.ascent, regular.average_width()), (13, 11, 5));
        assert_eq!(regular.text_width(letters), 323);
        assert_eq!((regular.text_width(letters) + 26) / 52, 6);
        let widths: Vec<i32> = b"AMWimlx 0.".iter().map(|&b| regular.advance(b)).collect();
        assert_eq!(widths, [7, 9, 11, 2, 8, 2, 5, 3, 6, 3]);
        assert_eq!(regular.text_width(b"Cancel"), 33);
        let bold = pick_face(13, true);
        assert_eq!((bold.height, bold.ascent), (13, 11));
        // (Windows-1252's 0x80-0x9F too, #695.)
        for byte in 0x20..=0xFFu8 {
            assert_eq!(bold.advance(byte), regular.advance(byte) + 1, "{byte:#x}");
        }
        // Bold covers each regular pixel and the one to its right.
        for y in 0..13 {
            for x in 0..regular.advance(b'A') {
                if regular.pixel(b'A', x, y) {
                    assert!(bold.pixel(b'A', x, y) && bold.pixel(b'A', x + 1, y));
                }
            }
        }
    }

    /// #550: the 16- and 20-pixel faces are Wine's MS Sans Serif 10 and
    /// 12 with the widths of Windows' (cells 16 and 20, ascents 13 and
    /// 16, tmAveCharWidth 7 and 8, "A-Za-z" 405 and 483 pixels: base
    /// units 8 x 16 and 9 x 20); a LOGFONT of 10 or 12 points (-13, -16)
    /// takes them, and their bold is emboldened as GDI does.
    #[test]
    fn the_ms_sans_serif_10_and_12_faces_have_windows_widths() {
        let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
        for (cell, ascent, average, width, units, sample) in [
            (16, 13, 7, 405, 8, [9, 11, 13, 3, 11, 3, 6, 3, 7, 3]),
            (20, 16, 8, 483, 9, [11, 13, 15, 3, 13, 3, 7, 4, 9, 4]),
        ] {
            let regular = pick_face(cell, false);
            assert_eq!((regular.height, regular.ascent, regular.average_width()), (cell, ascent, average));
            assert_eq!(regular.text_width(letters), width);
            assert_eq!((regular.text_width(letters) + 26) / 52, units);
            let widths: Vec<i32> = b"AMWimlx 0.".iter().map(|&b| regular.advance(b)).collect();
            assert_eq!(widths, sample, "{cell}");
            let bold = pick_face(cell, true);
            assert_eq!((bold.height, bold.ascent, bold.average_width()), (cell, ascent, average + 1));
            assert_eq!(bold.text_width(letters), width + 52);
        }
        // A request in points: -13 (10) and -16 (12) are cells of 16 and 19
        // pixels (character height + 20 %), the faces of 16 and 20.
        assert_eq!(pick_face(16, false).height, 16);
        assert_eq!(pick_face(19, false).height, 20);
    }

    /// #545, #550: the System font's face (Wine's) has Windows' System
    /// font's metrics at 96 dpi: 16 pixels, ascent 13, bold,
    /// tmAveCharWidth 7 (dfAvgWidth, not the width of "x", 8), "A-Za-z"
    /// 429 pixels (base units 8 x 16); only the name System takes it.
    #[test]
    fn the_system_face_has_the_system_fonts_widths() {
        let system = system_face();
        assert!(system.system && system.bold);
        assert_eq!((system.height, system.ascent, system.average_width()), (16, 13, 7));
        assert_eq!(system.advance(b'x'), 8);
        assert_eq!(system.text_width(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"), 429);
        assert!(!pick_face(16, true).system && !pick_face(16, false).system);
    }

    #[test]
    fn line_excludes_last_point() {
        let points = line_points(0, 0, 3, 0, false);
        assert_eq!(points, vec![(0, 0), (1, 0), (2, 0)]);
    }

    #[test]
    fn a_line_between_two_pixels_takes_the_upper_or_left_one() {
        // Windows, MM_TEXT, LineTo (1,16) to (13,19) and back: the
        // steps are at 3, 7 and 11 both ways (#1104).
        let there = line_points(1, 16, 13, 19, true);
        assert_eq!(there[..5], [(1, 16), (2, 16), (3, 16), (4, 17), (5, 17)]);
        assert_eq!(there.len(), 13);
        let mut back = line_points(13, 19, 1, 16, true);
        back.reverse();
        assert_eq!(back, there);
        // A steep one: the left pixel.
        assert_eq!(line_points(0, 0, 1, 2, true), [(0, 0), (0, 1), (1, 2)]);
        assert_eq!(line_points(1, 2, 0, 0, true), [(1, 2), (0, 1), (0, 0)]);
        assert_eq!(line_points(0, 0, -3, 3, false), [(0, 0), (-1, 1), (-2, 2)]);
        assert_eq!(line_points(4, 4, 4, 4, true), [(4, 4)]);
        assert!(line_points(4, 4, 4, 4, false).is_empty());
    }

    #[test]
    fn rectangle_polygon_fill_excludes_right_bottom() {
        let spans = polygon_spans(&[(0, 0), (4, 0), (4, 3), (0, 3)], false);
        assert_eq!(spans, vec![(0, 0, 4), (1, 0, 4), (2, 0, 4)]);
    }

    #[test]
    fn polygon_rows_take_each_edge_at_the_row_rounded_up() {
        // Wine's region.c scan (#317): the 45-degree edge from (0,0) to
        // (4,4) crosses row y at y, so row 0 is empty and row 3 is 0..3.
        assert_eq!(polygon_spans(&[(0, 0), (4, 4), (0, 4)], false), [(1, 0, 1), (2, 0, 2), (3, 0, 3)]);
        // A shallow edge, (0,0) to (6,2): x 3y. Pixel centres would have
        // given 0..2 and 0..5.
        assert_eq!(polygon_spans(&[(0, 0), (6, 2), (0, 2)], false), [(1, 0, 3)]);
        // Going left the same: (6,0) to (0,3) crosses row 1 at 4, row 2
        // at 2.
        assert_eq!(polygon_spans(&[(6, 0), (6, 3), (0, 3)], false), [(1, 4, 6), (2, 2, 6)]);
    }

    #[test]
    fn polygons_overlap_by_the_fill_mode_as_one_region() {
        let (a, b) = ([(0, 0), (4, 0), (4, 2), (0, 2)], [(2, 0), (6, 0), (6, 2), (2, 2)]);
        // ALTERNATE: where they overlap is out; WINDING (both the same
        // way round): in.
        assert_eq!(polypolygon_spans(&[&a, &b], false), [(0, 0, 2), (0, 4, 6), (1, 0, 2), (1, 4, 6)]);
        assert_eq!(polypolygon_spans(&[&a, &b], true), [(0, 0, 6), (1, 0, 6)]);
    }

    #[test]
    fn flood_fill_stays_inside_border() {
        let mut surface = Surface::new(5, 5, 24);
        for y in 0..5 {
            surface.put(2, y, 0xFF0000);
        }
        let clip = Region::from_rect(surface.bounds());
        let spans = flood_spans(&surface, &clip, 0, 0, 0, true);
        let covered: i32 = spans.iter().map(|s| s.2 - s.1).sum();
        assert_eq!(covered, 10);
    }

    #[test]
    fn built_in_font_has_both_weights() {
        let regular = pick_face(13, false);
        let bold = pick_face(13, true);
        assert_eq!(regular.height, 13);
        assert!(bold.bold);
        assert!(regular.text_width(b"Paint") > 10);
    }

    // ── Windows' region form and AlphaBlend's arithmetic (#257, #258) ──

    #[test]
    fn a_region_reads_back_in_y_x_bands_whatever_built_it() {
        // Two overlapping squares: three bands, top to bottom.
        let region = Region::from_rect(Rect::new(5, 5, 15, 15)).union(&Region::from_rect(Rect::new(0, 0, 10, 10)));
        assert_eq!(region.banded(), [Rect::new(0, 0, 10, 5), Rect::new(0, 5, 15, 10), Rect::new(5, 10, 15, 15)]);
        // Two halves of a rectangle side by side, and one above the
        // other: one rectangle.
        let halves = Region { rects: vec![Rect::new(5, 0, 10, 10), Rect::new(0, 0, 5, 10)] };
        assert_eq!(halves.banded(), [Rect::new(0, 0, 10, 10)]);
        let stacked = Region { rects: vec![Rect::new(0, 4, 10, 10), Rect::new(0, 0, 10, 4)] };
        assert_eq!(stacked.banded(), [Rect::new(0, 0, 10, 10)]);
        // A square with a hole: within a band left to right, and the
        // bands with the same columns above and below the hole apart.
        let ring = Region::from_rect(Rect::new(0, 0, 9, 9)).subtract_rect(&Rect::new(3, 3, 6, 6));
        assert_eq!(ring.banded(), [Rect::new(0, 0, 9, 3), Rect::new(0, 3, 3, 6), Rect::new(6, 3, 9, 6), Rect::new(0, 6, 9, 9)]);
        assert!(Region::empty().banded().is_empty());
        assert_eq!(ring.normalized().rects, ring.banded());
    }

    #[test]
    fn alpha_blend_with_a_constant_alpha_mixes_each_channel_rounded() {
        let half = Blend { constant: 128, per_pixel: false };
        // (s * a + d * (255 - a) + 127) / 255 per channel: red over white.
        assert_eq!(blend_pixel(0xFF_FFFF, 0, 0xFF_0000, 0, half), (0xFF_7F7F, 0));
        let quarter = Blend { constant: 0x40, per_pixel: false };
        assert_eq!(blend_pixel(0, 0, 0x00_00FF, 0xFF, quarter), (0x00_0040, 0x40));
        // 255 is the source, 0 the destination.
        assert_eq!(blend_pixel(0x12_3456, 0x99, 0xAB_CDEF, 0x11, Blend { constant: 255, per_pixel: false }), (0xAB_CDEF, 0x11));
        assert_eq!(blend_pixel(0x12_3456, 0x99, 0xAB_CDEF, 0x11, Blend { constant: 0, per_pixel: false }), (0x12_3456, 0x99));
    }

    #[test]
    fn alpha_blend_with_source_alpha_adds_a_premultiplied_source_to_what_shows_through() {
        let opaque = Blend { constant: 255, per_pixel: true };
        // Half-transparent red (premultiplied: 0x80 of red at alpha 0x80)
        // over white: 0x80 + 255 * 127 / 255 rounded.
        assert_eq!(blend_pixel(0xFF_FFFF, 0x11, 0x80_0000, 0x80, opaque), (0xFF_7F7F, 0x80 + 8));
        // Alpha 0: the destination; alpha 255: the source.
        assert_eq!(blend_pixel(0x12_3456, 0x99, 0, 0, opaque), (0x12_3456, 0x99));
        assert_eq!(blend_pixel(0x12_3456, 0x99, 0xAB_CDEF, 0xFF, opaque), (0xAB_CDEF, 0xFF));
        // The constant alpha scales the source's colour and alpha first.
        let half = Blend { constant: 128, per_pixel: true };
        assert_eq!(blend_pixel(0, 0, 0xFF_FFFF, 0xFF, half), (0x80_8080, 0x80));
        // A source that is not premultiplied stops at white.
        assert_eq!(blend_pixel(0xFF_FFFF, 0, 0xFF_FFFF, 0x10, opaque), (0xFF_FFFF, 0x10));
    }
}
