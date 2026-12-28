//! Which part of a window's surface a program's drawing changed (#2525).
//!
//! The desktop knew only that a program drew (its count of changes,
//! `GuiState::drawn`): a picture 64 pixels square, which Firefox's software
//! renderer draws with StretchDIBits for a small animation, made it copy
//! the whole of each of the program's surfaces and compose the screen
//! again. The calls that put a picture into a window (BitBlt, StretchBlt,
//! StretchDIBits, SetDIBitsToDevice) note here which rectangle the change
//! they counted was, and the desktop asks what changed since the count its
//! copy was made at. A count with no rectangle (any other drawing) may
//! have changed anything: the answer is then "all of it", as before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Rect, Region};

/// How many changes are kept: a program that draws more pictures between
/// two of the desktop's looks has the whole of its surfaces copied.
pub const KEPT: usize = 64;

/// The last changes whose rectangle is known, oldest first: the count
/// after the change, the top-level window, and where in its surface.
#[derive(Clone, Debug, Default)]
pub struct DrawnParts {
    noted: Vec<(u64, u32, Rect)>,
}

impl DrawnParts {
    /// The change that made the program's count `count` was inside `rect`
    /// of top-level window `hwnd`'s surface.
    pub fn note(&mut self, count: u64, hwnd: u32, rect: Rect) {
        if self.noted.len() == KEPT {
            self.noted.remove(0);
        }
        self.noted.push((count, hwnd, rect));
    }

    /// The part of window `hwnd`'s surface that changed while the
    /// program's count went from `from` to `to` (empty: other windows'
    /// did). None: it may be any of it.
    pub fn since(&self, hwnd: u32, from: u64, to: u64) -> Option<Region> {
        let changes = usize::try_from(to.checked_sub(from)?).ok()?;
        // Every count between them must be here, one after another.
        let noted = &self.noted[self.noted.len().checked_sub(changes)?..];
        if !noted.iter().zip(from + 1..).all(|(&(count, ..), want)| count == want) {
            return None;
        }
        Some(noted.iter().filter(|&&(_, of, _)| of == hwnd).fold(Region::empty(), |part, (_, _, rect)| part.union_rect(rect)))
    }
}
