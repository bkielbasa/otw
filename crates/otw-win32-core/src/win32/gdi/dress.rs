//! What a window shows besides its surface, compared from one of the
//! desktop's frames to the next (#2995): how it is composed (see-through,
//! glass), the caption buttons the DWM draws and the layer over it (an
//! OpenGL picture, another process's frame). A window with any of these
//! made every frame a whole one, itself changed or not and covered or not:
//! an animation 80 pixels square in a maximized Firefox (whose caption is
//! glass) with a 3D view open behind it composed and compared the screen.
//!
//! A layer's frames come whole, however little of them is new: which part
//! differs from the frame before is found once, as the frame is put in
//! place ([`LayerChanges`]), and the desktop composes and shows that.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{LayerShot, WindowShot};
use crate::win32::gfx::{Rect, Region};

#[cfg(test)]
#[path = "dress_tests.rs"]
mod tests;

/// How many of a layer's last frames are remembered: a program that shows
/// more between two of the desktop's has its whole layer composed.
const KEPT: usize = 8;

/// Counts the frames of all layers, so that none has the number of
/// another's (a layer dropped and made again).
static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Which part of a layer each of its last frames changed.
#[derive(Clone, Debug, Default)]
pub struct LayerChanges {
    /// The number of the frame it shows (0: none yet).
    now: u64,
    /// The last changes, oldest first: the frame before, the frame, and
    /// where in the layer they differ.
    steps: Vec<(u64, u64, Rect)>,
}

impl LayerChanges {
    /// The number of the frame it shows.
    pub fn now(&self) -> u64 {
        self.now
    }

    /// Another frame, that differs from the one before inside `part` (in
    /// the layer's coordinates).
    pub fn frame(&mut self, part: Rect) {
        let next = FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if self.steps.len() == KEPT {
            self.steps.remove(0);
        }
        self.steps.push((self.now, next, part));
        self.now = next;
    }

    /// Where the frame shown differs from frame `before`; None when that
    /// is not known (all of it may).
    pub fn since(&self, before: u64) -> Option<Region> {
        let mut part = Region::empty();
        let mut at = self.now;
        for &(was, is, rect) in self.steps.iter().rev() {
            if at == before {
                break;
            }
            if is != at {
                return None;
            }
            part = part.union_rect(&rect);
            at = was;
        }
        (at == before).then_some(part)
    }
}

/// The box of the pixels of `new` that differ from `old`, both `width` to
/// a row; None: none does. A picture that changed all over (a video's) is
/// known to have by its first and last rows; one that changed little is
/// compared a row at a time.
pub fn changed_box(old: &[u32], new: &[u32], width: usize) -> Option<Rect> {
    if width == 0 {
        return None;
    }
    let differs = |(a, b): (&[u32], &[u32])| a != b;
    let rows = || old.chunks_exact(width).zip(new.chunks_exact(width));
    let top = rows().position(differs)?;
    let bottom = rows().rposition(differs)? + 1;
    let (mut left, mut right) = (width, 0);
    for (a, b) in rows().skip(top).take(bottom - top) {
        if left == 0 && right == width {
            break;
        }
        // (Only what is outside the box so far.)
        if let Some(first) = a[..left].iter().zip(&b[..left]).position(|(p, q)| p != q) {
            left = first;
        }
        if let Some(last) = a[right..].iter().zip(&b[right..]).rposition(|(p, q)| p != q) {
            right += last + 1;
        }
    }
    Some(Rect::new(left as i32, top as i32, right as i32, bottom as i32))
}

/// A window's looks as a frame showed it, besides its surface's pixels and
/// its caret ([`WindowShot::dress`]).
#[derive(Clone, Debug)]
pub struct Dress {
    look: crate::win32::see_through::Look,
    dwm: Option<crate::win32::dwmcaption::Shot>,
    layer: Option<LayerDress>,
}

/// A layer without its picture.
#[derive(Clone, Debug)]
struct LayerDress {
    /// Its place on the window's surface, and how it is composed.
    kind: (Rect, bool, bool),
    region: Region,
    changes: LayerChanges,
}

impl Default for Dress {
    /// An opaque window with nothing over its surface.
    fn default() -> Self {
        Self { look: crate::win32::see_through::Look::Opaque, dwm: None, layer: None }
    }
}

impl WindowShot {
    /// Its looks besides its surface's pixels and its caret.
    pub fn dress(&self) -> Dress {
        let layer = self.layer.as_ref().map(|layer: &LayerShot| LayerDress {
            kind: (Rect::sized(layer.x, layer.y, layer.width, layer.height), layer.alpha, layer.translucent),
            region: layer.region.clone(),
            changes: layer.changes.clone(),
        });
        Dress { look: self.look, dwm: self.dwm.clone(), layer }
    }
}

impl Dress {
    /// What of the window, in its surface's coordinates, looks different
    /// from `before` by this; None: all of it may.
    pub fn changed_since(&self, before: &Dress) -> Option<Region> {
        if self.look != before.look || self.dwm != before.dwm {
            return None;
        }
        Some(match (&before.layer, &self.layer) {
            (None, None) => Region::empty(),
            (Some(one), None) | (None, Some(one)) => one.region.clone(),
            (Some(was), Some(is)) => {
                let part = (was.kind == is.kind && was.region == is.region).then(|| is.changes.since(was.changes.now())).flatten();
                match part {
                    Some(mut part) => {
                        part.offset(is.kind.0.left, is.kind.0.top);
                        part.intersect(&is.region)
                    }
                    None => was.region.union(&is.region),
                }
            }
        })
    }
}
