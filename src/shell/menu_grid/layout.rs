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

/// The Menu's width at 100 %: six tiles of 96 across (#1815).
pub const WIDTH: i32 = 608;
/// Tiles across the grid.
pub const COLUMNS: usize = 6;
/// Rows of tiles at most.
pub const ROWS: usize = 3;
/// The spacing the Menu is laid out in at 100 %: 24 around its inside,
/// 16 between its parts, 12 under the title.
const PAD: i32 = 24;
const GAP: i32 = 16;
const UNDER_TITLE: i32 = 12;
const SEARCH: i32 = 36;
const HEADER: i32 = 28;
/// A tile's height: a 32-pixel icon over two lines of its name.
pub const TILE: i32 = 92;
pub const ROW: i32 = 30;
const FOOTER: i32 = 64;
/// A button of the band (Documents, power) and the icon in it.
pub const BAND_BUTTON: i32 = 40;
pub const BAND_ICON: i32 = 20;
/// Room between the Menu and the taskbar, and the screen's edges.
const MARGIN: i32 = 12;
/// Inside a tile at 100 %: its highlight inset from its place, the icon
/// from the highlight's top, the name from the icon, the name's lines.
const TILE_INSET: i32 = 2;
pub const TILE_TOP: i32 = 12;
pub const NAME_GAP: i32 = 8;
pub const NAME_LINE: i32 = 16;

/// A tile's highlight in its place `rect`.
pub fn tile_cell(rect: Rect, s: Scale) -> Rect {
    rect.inflate(-s.px(TILE_INSET), -s.px(TILE_INSET))
}

/// A tile's name as it shows in `width`: its words over two lines at
/// most, what does not fit on the second cut with "...".
pub fn tile_name(name: &str, width: i32, s: Scale) -> Vec<String> {
    use crate::shell::panel;
    let lines = panel::wrap(name, width, panel::TEXT, s);
    match lines.as_slice() {
        [] => Vec::new(),
        [one] => vec![panel::fit(one, width, false, panel::TEXT, s)],
        [first, ..] => {
            let rest = name.strip_prefix(first.as_str()).map(|r| r.trim_start().to_owned()).unwrap_or_else(|| lines[1..].join(" "));
            let first = panel::fit(first, width, false, panel::TEXT, s);
            vec![first, panel::fit(&rest, width, false, panel::TEXT, s)]
        }
    }
}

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
    /// What it was made for: the button's middle, the bottom, the
    /// screen's width ([`Layout::with_rows`]).
    pub anchor: (i32, i32, i32),
}

/// The rows of tiles `tiles` pins fill: one at least, [`ROWS`] at most
/// (more scroll).
pub fn rows_for(tiles: usize) -> usize {
    tiles.div_ceil(COLUMNS).clamp(1, ROWS)
}

impl Layout {
    /// The Menu over the taskbar: its bottom `bottom`, centred on `centre`
    /// (the Menu button's middle), kept on a screen `screen`, as tall as
    /// [`ROWS`] rows of tiles (or as many as fit).
    pub fn new(centre: i32, bottom: i32, screen_width: i32, s: Scale) -> Layout {
        Layout::sized(centre, bottom, screen_width, ROWS, s)
    }

    /// The same Menu with room for `rows` rows of tiles (#1815: fitted to
    /// the pins, not taller), or as many as fit.
    pub fn with_rows(&self, rows: usize) -> Layout {
        let (centre, bottom, width) = self.anchor;
        Layout::sized(centre, bottom, width, rows, self.scale)
    }

    fn sized(centre: i32, bottom: i32, screen_width: i32, wanted: usize, s: Scale) -> Layout {
        let margin = s.px(MARGIN);
        let width = s.px(WIDTH).min(screen_width - 2 * margin);
        let fixed = s.px(PAD) + s.px(SEARCH) + s.px(GAP) + s.px(HEADER) + s.px(UNDER_TITLE) + s.px(GAP) + s.px(FOOTER);
        let room = bottom - margin - fixed;
        let rows = ((room / s.px(TILE)).max(1) as usize).min(wanted.clamp(1, ROWS));
        let height = fixed + rows as i32 * s.px(TILE);
        let left = (centre - width / 2).clamp(margin, (screen_width - margin - width).max(margin));
        let rect = Rect::sized(left, bottom - height, width, height);
        let inner = Rect::new(rect.left + s.px(PAD), rect.top + s.px(PAD), rect.right - s.px(PAD), rect.bottom);
        let search = Rect::sized(inner.left, inner.top, inner.width(), s.px(SEARCH));
        let header = Rect::sized(inner.left, search.bottom + s.px(GAP), inner.width(), s.px(HEADER));
        let body = Rect::sized(inner.left - s.px(8), header.bottom + s.px(UNDER_TITLE), inner.width() + s.px(16), rows as i32 * s.px(TILE));
        let footer = Rect::new(rect.left, rect.bottom - s.px(FOOTER), rect.right, rect.bottom);
        // The band: the user at the left, Documents, then power at the far
        // right, each a square button as the taskbar's.
        let button = s.px(BAND_BUTTON);
        let mid = footer.top + (footer.height() - button) / 2;
        let power = Rect::sized(inner.right - button + s.px(8), mid, button, button);
        let documents = Rect::sized(power.left - s.px(4) - button, mid, button, button);
        let user = Rect::new(inner.left - s.px(8), mid, documents.left - s.px(GAP), mid + button);
        Layout { rect, search, header, body, footer, user, documents, power, rows, scale: s, anchor: (centre, bottom, screen_width) }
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
