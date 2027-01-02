//! An image list's image with its alpha, and what ImageList_Draw,
//! ImageList_DrawEx and ImageList_DrawIndirect draw of it pixel by pixel,
//! as Windows does (measured: `scripts/windows-oracle/il2096.c` and
//! `il2105.c`, #2096 and #2105).
//!
//! comctl32 6 keeps a 32-bit image with any alpha set premultiplied
//! (each channel `round(c * a / 255)`) and draws it so: the colour plus
//! what its alpha leaves of what is under it, `c + round(d * (255 - a) /
//! 255)`, whatever its mask. An image without alpha, and every image with
//! comctl32 5, is opaque where its mask (or colour key) does not make it
//! see-through ([`IconImage`]'s `None` pixels).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{gfx::Rgb, icon::IconImage};

pub const ILD_TRANSPARENT: u32 = 0x1;
pub const ILD_BLEND25: u32 = 0x2;
pub const ILD_BLEND50: u32 = 0x4;
pub const ILD_MASK: u32 = 0x10;
pub const ILD_IMAGE: u32 = 0x20;
pub const ILD_OVERLAYMASK: u32 = 0xF00;
pub const ILD_PRESERVEALPHA: u32 = 0x1000;

/// One image of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListImage {
    /// As OTW's icons are: `None` where it is see-through. An image kept
    /// by its alpha shows here where its alpha is 0x80 or more (in its
    /// own colour), for what draws it without blending.
    pub image: IconImage,
    /// comctl32 6's 32-bit image with alpha.
    pub alpha: Option<AlphaImage>,
    /// Palette indices (row by row) in an indexed (`<= 8`-bit) list:
    /// hidden pixels keep 0 while `image.pixels` has `None`.
    pub indices: Option<Vec<u8>>,
}

/// An image kept by its alpha.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlphaImage {
    /// 0xAARRGGBB, premultiplied, row by row, as Windows keeps them.
    pub pixels: Vec<u32>,
    /// The list's mask: true where it is 1 (see-through).
    pub mask: Vec<bool>,
}

impl core::ops::Deref for ListImage {
    type Target = IconImage;
    fn deref(&self) -> &IconImage {
        &self.image
    }
}

impl From<IconImage> for ListImage {
    fn from(image: IconImage) -> Self {
        ListImage { image, alpha: None, indices: None }
    }
}

impl PartialEq<IconImage> for ListImage {
    fn eq(&self, other: &IconImage) -> bool {
        self.alpha.is_none() && self.image == *other
    }
}

/// A channel times `a` / 255, rounded.
fn scaled(c: u32, a: u32) -> u32 {
    (c * a + 127) / 255
}

/// Each colour channel of `colour` through `f`.
fn channels(colour: u32, f: impl Fn(u32, u32) -> u32) -> u32 {
    [16, 8, 0].iter().map(|&shift| f(colour >> shift & 0xFF, shift).min(255) << shift).fold(0, |all, c| all | c)
}

/// A straight 0xAARRGGBB pixel premultiplied as comctl32 6 keeps it.
pub fn premultiplied(argb: u32) -> u32 {
    let a = argb >> 24;
    a << 24 | channels(argb, |c, _| scaled(c, a))
}

/// A premultiplied pixel's own colour (rounded down, as ImageList_GetIcon
/// gives it: 0x80201008 is 0x803F1F0F); 0 at alpha 0.
pub fn unpremultiplied(argb: u32) -> u32 {
    let a = argb >> 24;
    if a == 0 {
        return 0;
    }
    a << 24 | channels(argb, |c, _| c * 255 / a)
}

/// Premultiplied `colour` (alpha `a`) over `under` (0xRRGGBB): the colour
/// plus what the alpha leaves of the destination.
pub fn over(colour: u32, a: u32, under: Rgb) -> Rgb {
    channels(colour, |c, shift| c + scaled(under >> shift & 0xFF, 255 - a))
}

impl ListImage {
    /// An image kept by its alpha: `pixels` premultiplied, `mask` true
    /// where the list's mask is 1.
    pub fn with_alpha(width: i32, height: i32, pixels: Vec<u32>, mask: Vec<bool>) -> Self {
        let shown = pixels.iter().map(|&p| (p >> 24 >= 0x80).then(|| unpremultiplied(p) & 0xFF_FFFF)).collect();
        ListImage { image: IconImage { width, height, pixels: shown }, alpha: Some(AlphaImage { pixels, mask }), indices: None }
    }

    /// Whether pixel `at` is see-through by the mask (an image kept by
    /// its alpha: its list's mask).
    pub fn hidden(&self, at: usize) -> bool {
        match &self.alpha {
            Some(alpha) => alpha.mask.get(at).copied().unwrap_or(true),
            None => !matches!(self.image.pixels.get(at), Some(Some(_))),
        }
    }

    /// Turned round left to right.
    pub fn reflected(&self) -> ListImage {
        let width = self.image.width.max(1) as usize;
        let turn = |pixels: &mut [u32]| pixels.chunks_mut(width).for_each(<[u32]>::reverse);
        let mut image = self.clone();
        image.image.pixels.chunks_mut(width).for_each(<[Option<Rgb>]>::reverse);
        if let Some(alpha) = &mut image.alpha {
            turn(&mut alpha.pixels);
            alpha.mask.chunks_mut(width).for_each(<[bool]>::reverse);
        }
        if let Some(indices) = &mut image.indices {
            indices.chunks_mut(width).for_each(<[u8]>::reverse);
        }
        image
    }

    /// The premultiplied pixel `at` and its alpha, as a 32-bit list of
    /// comctl32 6 blends it: an image without alpha is opaque where it
    /// shows. None where such an image is see-through.
    fn premultiplied_at(&self, at: usize) -> Option<(u32, u32)> {
        match &self.alpha {
            Some(alpha) => alpha.pixels.get(at).map(|&p| (p & 0xFF_FFFF, p >> 24)),
            None => self.image.pixels.get(at).copied().flatten().map(|c| (c & 0xFF_FFFF, 255)),
        }
    }
}

/// How an image is drawn: DrawEx's style, colours and the list's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// `ILD_*` (the overlay bits left out).
    pub style: u32,
    /// The colour drawn under it (rgbBk, or the list's own with
    /// CLR_DEFAULT); None: what is in the DC (CLR_NONE).
    pub background: Option<Rgb>,
    /// rgbFg: None for CLR_NONE, the highlight colour for CLR_DEFAULT.
    pub foreground: Option<Rgb>,
    /// rgbFg was CLR_DEFAULT.
    pub default_foreground: bool,
    /// ImageList_DrawIndirect's ILS_ALPHA opacity (255: none).
    pub opacity: u32,
    /// The list has ILC_MASK.
    pub masked: bool,
    /// The list is 32-bit (ILC_COLOR32).
    pub deep: bool,
    /// comctl32 6 draws it.
    pub comctl6: bool,
    /// What `ILD_IMAGE` draws where the mask is 1 (entry 0 of an indexed
    /// list's colour table, 0 otherwise).
    pub hidden_colour: Rgb,
}

impl Look {
    /// ILD_NORMAL of a list with a mask, nothing under it.
    pub fn normal(comctl6: bool) -> Look {
        Look { style: 0, background: None, foreground: None, default_foreground: true, opacity: 255, masked: true, deep: true, comctl6, hidden_colour: 0 }
    }
}

/// What `image`'s pixel `at`, at (`x`, `y`) of it, draws over `under`
/// (0xAARRGGBB: a 32-bit bitmap's alpha too) with `look`, 0xAARRGGBB as
/// Windows leaves it (a blended pixel's alpha is the image's plus what it
/// leaves of the destination's, a copied one's its own, 0); None: the
/// destination is left.
pub fn drawn(image: &ListImage, at: usize, (x, y): (i32, i32), under: u32, look: &Look) -> Option<u32> {
    let style = look.style;
    let hidden = image.hidden(at);
    let background = look.background.filter(|_| style & ILD_TRANSPARENT == 0);
    // ILD_MASK of a list with a mask: the mask as SRCAND does (black where
    // the image shows); a list without one draws its image.
    if style & ILD_MASK != 0 && look.masked {
        return (!hidden).then_some(0);
    }
    let blend = style & (ILD_BLEND25 | ILD_BLEND50);
    let alpha_path = look.comctl6 && (image.alpha.is_some() || (look.deep && blend != 0));
    if alpha_path {
        // ILD_PRESERVEALPHA: the kept pixels copied, alpha and all.
        if style & ILD_PRESERVEALPHA != 0 && image.alpha.is_some() {
            return (!(hidden && look.masked)).then(|| image.premultiplied_at(at).map_or(0, |(c, a)| a << 24 | c));
        }
        let Some((mut colour, mut a)) = image.premultiplied_at(at) else { return background };
        let mut opacity = look.opacity.min(255);
        if blend != 0 {
            let half = blend & ILD_BLEND50 != 0;
            match look.foreground {
                // The highlight colour mixed into the (premultiplied)
                // colour, a quarter or a half (in 256ths, rounded down),
                // where the alpha is over 0x80.
                Some(highlight) if look.default_foreground => {
                    let k = if half { 128 } else { 64 };
                    if a > 0x80 {
                        colour = channels(colour, |c, shift| ((highlight >> shift & 0xFF) * k + c * (256 - k)) >> 8);
                    }
                }
                // Another colour: the image at a quarter's or a half's
                // opacity.
                Some(_) => opacity = scaled(opacity, if half { 128 } else { 64 }),
                // CLR_NONE: at half its opacity, and not where the mask
                // is 1.
                None => {
                    if hidden && look.masked {
                        return None;
                    }
                    opacity = scaled(opacity, 128);
                }
            }
        }
        if opacity < 255 {
            colour = channels(colour, |c, _| scaled(c, opacity));
            a = scaled(a, opacity);
        }
        let base = background.unwrap_or(under);
        return Some((a + scaled(base >> 24, 255 - a)) << 24 | over(colour, a, base & 0xFF_FFFF));
    }
    let colour = image.image.pixels.get(at).copied().flatten();
    // ILD_IMAGE: the image whatever the mask (entry 0 where it is 1).
    if style & ILD_IMAGE != 0 {
        return Some(colour.unwrap_or(look.hidden_colour) & 0xFF_FFFF);
    }
    let Some(mut colour) = colour.map(|c| c & 0xFF_FFFF) else { return background };
    if blend != 0 {
        // A dither: comctl32 5's ILD_BLEND25 is its ILD_BLEND50, every
        // other pixel; comctl32 6's every other pixel of every other row.
        let half = blend & ILD_BLEND50 != 0 || !look.comctl6;
        let even = |v: i32| v.rem_euclid(2) == 0;
        let pattern = if half { even(x + y) } else { even(x) && even(y) };
        match look.foreground {
            Some(foreground) if pattern => colour = foreground,
            Some(_) => {}
            // CLR_NONE: a list with a mask leaves the destination at the
            // other pixels (comctl32 6's ILD_BLEND25 at its pattern's); one
            // without makes the pattern's black.
            None if look.masked => {
                if pattern == (look.comctl6 && !half) {
                    return None;
                }
            }
            None if pattern => colour = 0,
            None => {}
        }
    }
    // ILS_ALPHA: drawn as an opaque pixel (alpha 0xFF) at that opacity
    // (each part rounded: 0x9F8F87 at 0x80 over 0xF0F0F0 is 0xC8C0BC).
    if look.opacity < 255 {
        let k = look.opacity;
        colour = (k + scaled(under >> 24, 255 - k)) << 24 | over(channels(colour, |c, _| scaled(c, k)), k, under & 0xFF_FFFF);
    }
    Some(colour)
}
