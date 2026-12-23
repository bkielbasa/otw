//! Glyphs drawn once (#1780): the pixels text draws of a glyph
//! (`Font::drawn_pixels`, `Font::subpixels`), kept in its face's data and
//! drawn again from there.
//!
//! Rasterising is nearly all of a TextOutW: measured on the host, a line
//! of 53 Selawik glyphs at -15 by its subpixels (six samples across a
//! pixel, sixteen up a row) took 3.3 ms of TextOutW's 3.3 ms, at -28 9 ms
//! of 8.9 ms; App Center's window, which draws about fifteen lines, spent
//! 40-130 ms of a 1104x701 paint there in a VM. Text draws the same few
//! glyphs over and over, so each is rasterised once.
//!
//! The key holds everything a glyph's pixels depend on beyond its face
//! (each face, and each variable font's instance, has data of its own):
//! the glyph, the size (pixels per em, unrounded: the fitted outline is of
//! the em exact, the subpixels' of the em rounded), how it is drawn
//! (standard smoothing's parts and whether OTW fits it, `autofit`; or the
//! subpixels' samples up a row and their rounding), made bold, the cell
//! it is cut off at, and whether OTW fits the face at all. (Which outline
//! ClearType draws, the programs run for ClearType or the one fitted for
//! standard smoothing, and whether it smooths up the page, #1775, are the
//! face's and its size's: `Font::cleartype_fitted`, the `rows` kept.) Only a font
//! drawn upright, unstretched, unslanted and not as
//! CLEARTYPE_NATURAL_QUALITY is kept ([`cacheable`]): the others' pixels
//! go through more of the font (its matrix and stretch).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::Arc;

use crate::win32::ttscan::Levels;

/// How a glyph's pixels are made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// `Font::pixels_as`: `parts` to a pixel's side, OTW's fit or not.
    Pixels { parts: i32, fit: bool },
    /// `Font::subpixels_as`: `rows` samples up a row, rounded by `bias`.
    Subpixels { rows: i32, bias: i32 },
}

/// What a drawn glyph is kept by (its face is the data it is kept in).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub glyph: u16,
    /// `Font::ppem`'s bits.
    pub ppem: u32,
    pub kind: Kind,
    pub bold: bool,
    /// The ascent and descent the pixels are cut off at.
    pub cell: (i32, i32),
    /// The face is one OTW fits (`Font::fit`).
    pub fitted_face: bool,
}

/// The most glyphs a face keeps: a program drawing many sizes does not
/// keep them all (about 60 bytes and a glyph's levels each).
pub const MOST: usize = 4096;

/// A face's drawn glyphs (None: the glyph has no pixels).
#[derive(Default)]
pub struct Drawn {
    glyphs: HashMap<Key, Option<Arc<Levels>>>,
}

impl Drawn {
    pub fn get(&self, key: &Key) -> Option<Option<Arc<Levels>>> {
        self.glyphs.get(key).cloned()
    }

    /// Keep `levels` for `key`; all are let go first when `MOST` are kept.
    pub fn keep(&mut self, key: Key, levels: Option<Arc<Levels>>) {
        if self.glyphs.len() >= MOST {
            self.glyphs.clear();
        }
        self.glyphs.insert(key, levels);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.glyphs.len()
    }
}

/// Whether a font's glyphs are kept: upright, unstretched, unslanted,
/// not CLEARTYPE_NATURAL_QUALITY (whose pixels depend on its matrix and
/// stretch too).
pub fn cacheable(angle: f32, x_scale: f32, stretched: bool, oblique: bool, natural: bool) -> bool {
    angle == 0.0 && x_scale == 1.0 && !stretched && !oblique && !natural
}

/// `levels` for `key` from `drawn`, made by `make` (outside the lock) the
/// first time.
pub fn get_or(drawn: &std::sync::Mutex<Drawn>, key: Key, make: impl FnOnce() -> Option<Levels>) -> Option<Levels> {
    let known = drawn.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key);
    if let Some(found) = known {
        return found.map(|levels| (*levels).clone());
    }
    let made = make();
    drawn.lock().unwrap_or_else(std::sync::PoisonError::into_inner).keep(key, made.clone().map(Arc::new));
    made
}

#[cfg(test)]
#[path = "glyph_cache_tests.rs"]
mod tests;
