//! Drawing the taskbar's square buttons (#1797): a rounded square under
//! the pointer, pressed or in use, the program's icon in its middle, and
//! the mark under the icon (running, in use, wants attention).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::Draw;

use super::group::Mark;
use crate::shell::icon_art::Picture;
use crate::shell::icons::{self, Bitmap};
use crate::shell::panel::{self, Scale};
use crate::win32::gfx::{Rect, Rgb};
use crate::win32::theme;
use crate::win32::user::Painter;

/// How a button looks besides its mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    /// The pointer is on it.
    pub hot: bool,
    /// The left button is held on it.
    pub pressed: bool,
    /// It has the keyboard (Win+T).
    pub focused: bool,
    /// What it opened (its menu, its windows' list, the Menu) is open.
    pub open: bool,
}

/// A button's icon side at 100 %.
pub const ICON: i32 = 24;

/// The rounded square behind a button: none when it is idle.
pub fn background(mark: Mark, look: Look) -> Option<Rgb> {
    if look.pressed {
        Some(theme::menu_hot())
    } else if mark == Mark::Attention {
        Some(theme::taskbar_flash())
    } else if look.hot || look.open || mark == Mark::Active {
        Some(theme::taskbar_active())
    } else {
        None
    }
}

/// The corners of a button's rounded square at 100 % (#1816).
pub const RADIUS: i32 = 6;

/// The mark under the icon: its rectangle and colour. A short pill for a
/// program that runs, a long one for the one in use (#1816: in
/// proportion to the 40-pixel button).
pub fn mark_rect(rect: Rect, mark: Mark, s: Scale) -> Option<(Rect, Rgb)> {
    let (width, colour) = match mark {
        Mark::None => return None,
        Mark::Running => (s.px(6), theme::text_disabled()),
        Mark::Active => (s.px(16), theme::accent()),
        Mark::Attention => (s.px(16), theme::taskbar_flash_line()),
    };
    let height = s.px(3);
    let mid = rect.left + rect.width() / 2;
    let bottom = rect.bottom - s.px(2);
    Some((Rect::new(mid - width / 2, bottom - height, mid - width / 2 + width, bottom), colour))
}

/// Where the icon of a button goes: centred, a pixel above the middle to
/// leave the mark room.
pub fn icon_rect(rect: Rect, s: Scale) -> Rect {
    let size = s.px(ICON);
    Rect::sized(rect.left + (rect.width() - size) / 2, rect.top + (rect.height() - size) / 2 - s.px(2), size, size)
}

/// One program's button.
pub fn button(p: &mut Painter<'_>, rect: Rect, icon: &Picture, mark: Mark, look: Look, s: Scale) {
    if let Some(fill) = background(mark, look) {
        theme::rounded(p, rect, s.px(RADIUS), fill);
    }
    let at = icon_rect(rect, s);
    icon.draw(p, at.left, at.top, at.width());
    if let Some((bar, colour)) = mark_rect(rect, mark, s) {
        theme::rounded(p, bar, bar.height() / 2, colour);
    }
    if look.focused {
        panel::ring(p, rect, s);
    }
}

/// The Menu button: OTW's four squares in the accent.
pub fn menu_button(p: &mut Painter<'_>, rect: Rect, look: Look, s: Scale) {
    if let Some(fill) = background(Mark::None, look) {
        theme::rounded(p, rect, s.px(RADIUS), fill);
    }
    // Two by two squares 9 pixels each at 100 %: 20 across, as tall as a
    // program's icon looks in its 24 (#1816).
    let (cell, gap) = (s.px(9), s.px(2).max(1));
    let side = 2 * cell + gap;
    let (x, y) = (rect.left + (rect.width() - side) / 2, rect.top + (rect.height() - side) / 2);
    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let square = Rect::sized(x + dx * (cell + gap), y + dy * (cell + gap), cell, cell);
        theme::rounded(p, square, (cell / 5).max(1), theme::accent());
    }
    if look.focused {
        panel::ring(p, rect, s);
    }
}

/// The chevron holding the programs that did not fit: an arrow up.
pub fn chevron_button(p: &mut Painter<'_>, rect: Rect, look: Look, s: Scale) {
    if let Some(fill) = background(Mark::None, look) {
        theme::rounded(p, rect, s.px(RADIUS), fill);
    }
    let arm = s.px(5);
    let thick = (s.0 / 100).max(1);
    let (cx, cy) = (rect.left + rect.width() / 2, rect.top + rect.height() / 2 - arm / 2);
    for i in 0..=arm {
        for t in 0..thick {
            p.fill(Rect::sized(cx - i, cy + i + t, 1, 1), theme::text());
            p.fill(Rect::sized(cx + i, cy + i + t, 1, 1), theme::text());
        }
    }
    if look.focused {
        panel::ring(p, rect, s);
    }
}

/// A tip over the taskbar: `text` in a rounded box, centred over `x`,
/// its bottom at `bottom`, kept on a screen `width` wide.
pub fn tip(p: &mut Painter<'_>, text: &str, x: i32, bottom: i32, width: i32, s: Scale) -> Rect {
    let (rect, shown, (tx, ty)) = tip_place(text, x, bottom, width, s);
    theme::rounded_box(p, rect, s.px(4), theme::raised(), theme::border());
    p.utext_sized(tx, ty, &shown, theme::text(), false, s.text(panel::TEXT));
    rect
}

/// Where a [`tip`] goes: its box, its text as shown (cut to the screen)
/// and where that starts.
pub fn tip_place(text: &str, x: i32, bottom: i32, width: i32, s: Scale) -> (Rect, String, (i32, i32)) {
    let size = s.text(panel::TEXT);
    let text_w = crate::shell::glyphs::width_sized(text, false, size).min(width - s.px(40));
    let shown = crate::shell::glyphs::fit_by(text, text_w, |t| crate::shell::glyphs::width_sized(t, false, size));
    let (w, h) = (text_w + s.px(16), size + s.px(10));
    let left = (x - w / 2).clamp(s.px(2), (width - w - s.px(2)).max(0));
    let rect = Rect::sized(left, bottom - h, w, h);
    (rect, shown, (rect.left + s.px(8), rect.top + (h - size) / 2))
}

/// Draw `bitmap` `size` pixels square at (x, y): as it is at its own
/// size; made larger only by whole times (each pixel repeated, the icon
/// centred: a 16-pixel picture in a 20-pixel place stays 16, sharp, not
/// stretched unevenly); made smaller by averaging (a 32-pixel icon drawn
/// at 20 or 24 keeps its lines instead of dropping every other pixel). A
/// pixel shows where at least half of what it covers does.
pub fn draw_icon(p: &mut Painter<'_>, bitmap: &Bitmap, x: i32, y: i32, size: i32) {
    if bitmap.pixels.is_empty() || bitmap.width != bitmap.height {
        icons::draw(p, bitmap, x, y, size, false);
        return;
    }
    if bitmap.width <= size {
        let drawn = bitmap.width * (size / bitmap.width);
        icons::draw(p, bitmap, x + (size - drawn) / 2, y + (size - drawn) / 2, drawn, false);
        return;
    }
    for (dy, dx, rgb) in smooth(bitmap, size) {
        p.pixel(x + dx, y + dy, rgb);
    }
}

/// [`draw_icon`] of a window's icon with planes (#2111): the same place
/// and size, each pixel what its planes draw over what is under it (a
/// mask-1 pixel the screen XOR its colour, alpha blended), averaged over
/// what it covers where it is made smaller.
pub fn draw_shown(p: &mut Painter<'_>, shown: &icons::Shown, x: i32, y: i32, size: i32) {
    let bitmap = &shown.image;
    if shown.planes.is_none() || bitmap.width <= 0 || bitmap.height <= 0 || size <= 0 {
        return draw_icon(p, bitmap, x, y, size);
    }
    let (x, y, side) = if bitmap.width == bitmap.height && bitmap.width <= size {
        let drawn = bitmap.width * (size / bitmap.width);
        (x + (size - drawn) / 2, y + (size - drawn) / 2, drawn)
    } else {
        (x, y, size)
    };
    let (w, h) = (bitmap.width, bitmap.height);
    for dy in 0..side {
        let (y0, y1) = (dy * h / side, ((dy + 1) * h / side).max(dy * h / side + 1).min(h));
        for dx in 0..side {
            let (x0, x1) = (dx * w / side, ((dx + 1) * w / side).max(dx * w / side + 1).min(w));
            let under = p.under(x + dx, y + dy);
            let (mut count, mut sum) = (0u32, [0u32; 3]);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let rgb = shown.over(sx, sy, under).unwrap_or(under);
                    count += 1;
                    sum[0] += (rgb >> 16) & 0xFF;
                    sum[1] += (rgb >> 8) & 0xFF;
                    sum[2] += rgb & 0xFF;
                }
            }
            if count > 0 {
                let avg = |c: u32| (c + count / 2) / count;
                p.pixel(x + dx, y + dy, (avg(sum[0]) << 16) | (avg(sum[1]) << 8) | avg(sum[2]));
            }
        }
    }
}

/// The pixels of `bitmap` made `size` square by averaging ([`draw_icon`]):
/// (row, column, colour) of each that shows.
pub fn smooth(bitmap: &Bitmap, size: i32) -> Vec<(i32, i32, Rgb)> {
    let mut out = Vec::new();
    for dy in 0..size {
        let (y0, y1) = (dy * bitmap.height / size, ((dy + 1) * bitmap.height / size).max(dy * bitmap.height / size + 1));
        for dx in 0..size {
            let (x0, x1) = (dx * bitmap.width / size, ((dx + 1) * bitmap.width / size).max(dx * bitmap.width / size + 1));
            let (mut count, mut total, mut sum) = (0u32, 0u32, [0u32; 3]);
            for sy in y0..y1.min(bitmap.height) {
                for sx in x0..x1.min(bitmap.width) {
                    total += 1;
                    if let Some(rgb) = bitmap.pixels[(sy * bitmap.width + sx) as usize] {
                        count += 1;
                        sum[0] += (rgb >> 16) & 0xFF;
                        sum[1] += (rgb >> 8) & 0xFF;
                        sum[2] += rgb & 0xFF;
                    }
                }
            }
            if count > 0 && count * 2 >= total {
                let avg = |c: u32| (c + count / 2) / count;
                out.push((dy, dx, (avg(sum[0]) << 16) | (avg(sum[1]) << 8) | avg(sum[2])));
            }
        }
    }
    out
}
