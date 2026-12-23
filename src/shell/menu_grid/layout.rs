//! Where the parts of the Menu go (#1797): a search box at the top, a
//! title with the button between "Pinned" and "All programs", the body
//! (the grid of square tiles, or a list), and the band along the bottom
//! with the user, Documents and power. Pure geometry, at the taskbar's
//! scale; painting and hit tests both use it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::shell::panel::Scale;
use crate::win32::gfx::Rect;

/// The Menu's width at 100 %.
pub const WIDTH: i32 = 560;
/// Tiles across the grid.
pub const COLUMNS: usize = 6;
/// Rows of tiles at most.
pub const ROWS: usize = 3;
const PAD: i32 = 24;
const SEARCH: i32 = 36;
const HEADER: i32 = 28;
pub const TILE: i32 = 84;
pub const ROW: i32 = 30;
const FOOTER: i32 = 60;
/// Room between the Menu and the taskbar, and the screen's edges.
const MARGIN: i32 = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub rect: Rect,
    pub search: Rect,
    /// The title's line: its text at the left, the button at the right.
    pub header: Rect,
    /// The grid or the list.
    pub body: Rect,
    pub footer: Rect,
    pub user: Rect,
    pub documents: Rect,
    pub power: Rect,
    /// Rows of tiles that fit.
    pub rows: usize,
    pub scale: Scale,
}

impl Layout {
    /// The Menu over the taskbar: its bottom `bottom`, centred on `centre`
    /// (the Menu button's middle), kept on a screen `screen`.
    pub fn new(centre: i32, bottom: i32, screen_width: i32, s: Scale) -> Layout {
        let margin = s.px(MARGIN);
        let width = s.px(WIDTH).min(screen_width - 2 * margin);
        let fixed = s.px(PAD) + s.px(SEARCH) + s.px(16) + s.px(HEADER) + s.px(8) + s.px(16) + s.px(FOOTER);
        let room = bottom - margin - fixed;
        let rows = ((room / s.px(TILE)).max(1) as usize).min(ROWS);
        let height = fixed + rows as i32 * s.px(TILE);
        let left = (centre - width / 2).clamp(margin, (screen_width - margin - width).max(margin));
        let rect = Rect::sized(left, bottom - height, width, height);
        let inner = Rect::new(rect.left + s.px(PAD), rect.top + s.px(PAD), rect.right - s.px(PAD), rect.bottom);
        let search = Rect::sized(inner.left, inner.top, inner.width(), s.px(SEARCH));
        let header = Rect::sized(inner.left, search.bottom + s.px(16), inner.width(), s.px(HEADER));
        let body = Rect::sized(inner.left - s.px(8), header.bottom + s.px(8), inner.width() + s.px(16), rows as i32 * s.px(TILE));
        let footer = Rect::new(rect.left, rect.bottom - s.px(FOOTER), rect.right, rect.bottom);
        let button = s.px(40);
        let mid = footer.top + (footer.height() - button) / 2;
        let power = Rect::sized(inner.right - button + s.px(8), mid, button, button);
        let documents = Rect::sized(power.left - s.px(4) - button, mid, button, button);
        let user = Rect::new(inner.left - s.px(8), mid, documents.left - s.px(16), mid + button);
        Layout { rect, search, header, body, footer, user, documents, power, rows, scale: s }
    }

    /// Tile `n` of those in view (row by row).
    pub fn tile(&self, n: usize) -> Rect {
        let width = self.body.width() / COLUMNS as i32;
        let (row, column) = ((n / COLUMNS) as i32, (n % COLUMNS) as i32);
        Rect::sized(self.body.left + column * width, self.body.top + row * self.scale.px(TILE), width, self.scale.px(TILE))
    }

    /// How many tiles show at once.
    pub fn tiles_shown(&self) -> usize {
        self.rows * COLUMNS
    }

    /// How many list rows show at once.
    pub fn rows_shown(&self) -> usize {
        (self.body.height() / self.scale.px(ROW)).max(1) as usize
    }

    /// List row `n` of those in view.
    pub fn row(&self, n: usize) -> Rect {
        let height = self.scale.px(ROW);
        Rect::sized(self.body.left, self.body.top + n as i32 * height, self.body.width() - self.scale.px(6), height)
    }

    /// The button at the title's right, for a label `width` wide.
    pub fn switch(&self, width: i32) -> Rect {
        let w = width + self.scale.px(20);
        Rect::new(self.header.right - w + self.scale.px(4), self.header.top, self.header.right + self.scale.px(4), self.header.bottom)
    }
}
