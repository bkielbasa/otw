//! Notices as they come (#499): the cards above the taskbar, at the
//! bottom right, the newest nearest the taskbar, at the user's scale.
//!
//! Each card shows its sender's icon and name, a title, one or two lines
//! of text, a picture if it has one (a screenshot's, #504) and up to four
//! buttons; a click on the card does its main
//! action, × closes it. A card never takes the keyboard from the program
//! being typed in: Win+Shift+V (as on Windows) moves the keyboard to the
//! cards, where Tab, the arrows, Enter, Esc and Delete work as in every
//! panel (`panel`), and a screen reader hears each part.
//!
//! Pure: where the cards and their parts are is a function of the
//! notices, the screen and the scale ([`layout`]); drawing is last.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icons;
use super::notice::{Banner, Notice};
use super::panel::{self, Focus, Item, Role, Scale, TEXT};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

// Sizes at 100 %.
pub const WIDTH: i32 = 364;
const PAD: i32 = 12;
const ICON: i32 = 24;
const LINE: i32 = 18;
const CLOSE: i32 = 24;
const BUTTON_H: i32 = 28;
const GAP: i32 = 8;
/// A picture's height at most.
const PICTURE_H: i32 = 120;

/// A part of a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    /// The card itself (its main action).
    Body(u64),
    /// Its `n`th button.
    Choice(u64, u8),
    /// Its ×.
    Close(u64),
}

impl Id {
    /// The notice it belongs to.
    pub fn notice(self) -> u64 {
        match self {
            Self::Body(id) | Self::Choice(id, _) | Self::Close(id) => id,
        }
    }
}

/// Where the cards are, and their parts in reading order (the top card
/// first).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub cards: Vec<(u64, Rect)>,
    pub items: Vec<Item<Id>>,
}

impl Layout {
    /// The card at (x, y), if any.
    pub fn card_at(&self, x: i32, y: i32) -> Option<u64> {
        self.cards.iter().find(|(_, r)| r.contains(x, y)).map(|(id, _)| *id)
    }

    /// The part at (x, y): a button or the ×, else the card.
    pub fn part_at(&self, x: i32, y: i32) -> Option<Id> {
        let card = self.card_at(x, y)?;
        let part = self.items.iter().find(|i| i.id.notice() == card && !matches!(i.id, Id::Body(_)) && i.rect.contains(x, y)).map(|i| i.id);
        Some(part.unwrap_or(Id::Body(card)))
    }

    pub fn rect(&self, id: u64) -> Option<Rect> {
        self.cards.iter().find(|(n, _)| *n == id).map(|(_, r)| *r)
    }
}

/// The lines of text a card of `width` shows under its title (two at
/// most).
fn text_lines(notice: &Notice, width: i32, scale: Scale) -> Vec<String> {
    let (_, text) = notice.lines();
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        lines.extend(panel::wrap(paragraph, width, TEXT, scale));
    }
    if lines.len() > 2 {
        lines.truncate(2);
        let last = lines.pop().unwrap_or_default();
        lines.push(panel::fit(&format!("{last}\u{2026}"), width, false, TEXT, scale));
    }
    lines
}

/// Where the text starts in a card, and how wide it is.
fn text_box(card: Rect, scale: Scale) -> (i32, i32) {
    let left = card.left + scale.px(PAD + ICON + PAD);
    (left, card.right - scale.px(PAD) - left)
}

/// The size a notice's picture shows at in a text box `width` wide: its
/// shape kept, at most [`PICTURE_H`] tall, never larger than it is at
/// this scale.
pub fn picture_size(notice: &Notice, width: i32, scale: Scale) -> Option<(i32, i32)> {
    let picture = notice.picture.as_ref().filter(|p| p.width > 0 && p.height > 0)?;
    let (pw, ph) = (scale.px(picture.width).max(1), scale.px(picture.height).max(1));
    let max_h = scale.px(PICTURE_H);
    let mut w = pw.min(width.max(1));
    let mut h = (ph * w / pw).max(1);
    if h > max_h {
        h = max_h;
        w = (pw * h / ph).max(1);
    }
    Some((w, h))
}

/// A card's height for `notice`, `width` wide.
pub fn height(notice: &Notice, width: i32, scale: Scale) -> i32 {
    let s = scale;
    let text_w = width - s.px(PAD + ICON + PAD + PAD);
    let lines = text_lines(notice, text_w, s).len() as i32;
    let choices = if notice.choices.is_empty() { 0 } else { s.px(GAP + BUTTON_H) };
    let picture = picture_size(notice, text_w, s).map_or(0, |(_, h)| h + s.px(GAP));
    s.px(PAD) + s.px(LINE) * (2 + lines) + picture + choices + s.px(PAD)
}

/// Draw a picture into `rect` (nearest pixel), with a thin border.
pub fn draw_picture(p: &mut Painter<'_>, picture: &icons::Bitmap, rect: Rect) {
    let (w, h) = (rect.width().max(1), rect.height().max(1));
    for dy in 0..h {
        let sy = dy * picture.height / h;
        for dx in 0..w {
            let sx = dx * picture.width / w;
            if let Some(rgb) = picture.pixels[(sy * picture.width + sx) as usize] {
                p.pixel(rect.left + dx, rect.top + dy, rgb);
            }
        }
    }
    p.outline(rect.inflate(1, 1), theme::border());
}

/// Where a card's picture is, if it has one.
pub fn picture_rect(notice: &Notice, card: Rect, scale: Scale) -> Option<Rect> {
    let (left, width) = text_box(card, scale);
    let (w, h) = picture_size(notice, width, scale)?;
    let lines = text_lines(notice, width, scale).len() as i32;
    let top = card.top + scale.px(PAD) + scale.px(LINE) * (2 + lines) + scale.px(GAP) / 2;
    Some(Rect::sized(left, top, w, h))
}

/// Where the cards go: the bottom right, above the taskbar (`taskbar`
/// pixels tall), the newest (the last) at the bottom; those there is no
/// room for are left out (they show when the others go).
pub fn layout(banners: &[Banner], screen: (i32, i32), taskbar: i32, scale: Scale) -> Layout {
    let s = scale;
    let margin = s.px(panel::MARGIN);
    let width = s.px(WIDTH).min(screen.0 - 2 * margin).max(1);
    let right = screen.0 - margin;
    let mut bottom = screen.1 - taskbar - margin;
    let mut cards: Vec<(u64, Rect)> = Vec::new();
    for banner in banners.iter().rev() {
        let h = height(&banner.notice, width, s);
        if bottom - h < margin {
            break;
        }
        cards.push((banner.notice.id, Rect::new(right - width, bottom - h, right, bottom)));
        bottom -= h + s.px(GAP);
    }
    cards.reverse();
    let mut items = Vec::new();
    for (id, card) in &cards {
        let Some(notice) = banners.iter().map(|b| &b.notice).find(|n| n.id == *id) else { continue };
        let (title, text) = notice.lines();
        let mut name = format!("{}: {title}", notice.app.name);
        if !text.is_empty() {
            name.push_str(". ");
            name.push_str(text);
        }
        items.push(Item::new(Id::Body(*id), *card, Role::Button, name, "notification"));
        let close = s.px(CLOSE);
        items.push(Item::new(Id::Close(*id), Rect::sized(card.right - s.px(PAD / 2) - close, card.top + s.px(PAD / 2), close, close), Role::Button, "Dismiss", ""));
        if !notice.choices.is_empty() {
            let (left, width) = text_box(*card, s);
            let count = notice.choices.len() as i32;
            let gap = s.px(GAP);
            let w = (width - gap * (count - 1)) / count;
            let top = card.bottom - s.px(PAD) - s.px(BUTTON_H);
            for (i, choice) in notice.choices.iter().enumerate() {
                items.push(Item::new(Id::Choice(*id, i as u8), Rect::sized(left + i as i32 * (w + gap), top, w, s.px(BUTTON_H)), Role::Button, choice.label.clone(), ""));
            }
        }
    }
    Layout { cards, items }
}

/// Draw the cards: `hot` under the pointer, `focus` with the keyboard.
pub fn paint(p: &mut Painter<'_>, banners: &[Banner], layout: &Layout, hot: Option<Id>, focus: &Focus<Id>, scale: Scale) {
    let s = scale;
    for (id, card) in &layout.cards {
        let Some(notice) = banners.iter().map(|b| &b.notice).find(|n| n.id == *id) else { continue };
        let hot_card = hot.is_some_and(|h| h.notice() == *id);
        theme::rounded_box(p, *card, s.px(8), if hot_card { theme::raised() } else { theme::surface() }, theme::border());
        let icon = notice.icon.clone().map_or(icons::Picture::Art(notice.glyph), icons::Picture::Bitmap);
        icon.draw(p, card.left + s.px(PAD), card.top + s.px(PAD), s.px(ICON));
        let (left, width) = text_box(*card, s);
        let close_w = s.px(CLOSE + PAD / 2);
        let mut y = card.top + s.px(PAD);
        panel::text(p, left, y, &panel::fit(&notice.app.name, width - close_w, false, TEXT, s), theme::text_secondary(), false, TEXT, s);
        y += s.px(LINE);
        let (title, _) = notice.lines();
        panel::text(p, left, y, &panel::fit(title, width, true, TEXT, s), theme::text(), true, TEXT, s);
        y += s.px(LINE);
        for line in text_lines(notice, width, s) {
            panel::text(p, left, y, &line, theme::text_secondary(), false, TEXT, s);
            y += s.px(LINE);
        }
        if let (Some(picture), Some(rect)) = (&notice.picture, picture_rect(notice, *card, s)) {
            draw_picture(p, picture, rect);
        }
        for item in layout.items.iter().filter(|i| i.id.notice() == *id) {
            match item.id {
                Id::Close(_) => paint_close(p, item.rect, hot == Some(item.id), s),
                Id::Choice(..) => {
                    panel::face(p, item.rect, false, hot == Some(item.id), s);
                    let w = panel::width(&item.name, false, TEXT, s);
                    panel::text_in(p, item.rect, item.rect.left + (item.rect.width() - w) / 2, &item.name, theme::text(), false, s);
                }
                Id::Body(_) => {}
            }
        }
    }
    if let Some(item) = focus.ring.then(|| focus.item(&layout.items)).flatten() {
        panel::ring(p, item.rect, s);
    }
}

/// An ×: two strokes, as thick as the scale.
pub fn paint_close(p: &mut Painter<'_>, rect: Rect, hot: bool, scale: Scale) {
    if hot {
        theme::rounded(p, rect, scale.px(4), theme::menu_hot());
    }
    let arm = scale.px(4);
    let (cx, cy) = (rect.left + rect.width() / 2, rect.top + rect.height() / 2);
    let thick = (scale.0 / 100).max(1);
    for i in -arm..=arm {
        for t in 0..thick {
            p.fill(Rect::sized(cx + i + t, cy + i, 1, 1), theme::text());
            p.fill(Rect::sized(cx + i + t, cy - i, 1, 1), theme::text());
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::shell::notice::{Action, App, Board, Route};
    use crate::shell::Key;

    fn board(count: usize, choices: bool) -> Board {
        let mut board = Board::default();
        for i in 0..count {
            let mut n = Notice::new(App::program("TRAYW.EXE"), &format!("Title {i}"), "A line of text that may well need to wrap onto a second line in the card");
            if choices {
                n = n.choice("Open", Action::Nothing).choice("Later", Action::Dismiss);
            }
            board.post(n, Route::Banner { sound: false });
        }
        board.tick(crate::shell::now(), 5, true);
        board
    }

    #[test]
    fn cards_stack_above_the_taskbar_at_the_right_on_every_screen_and_scale() {
        for scale in [Scale(100), Scale(125), Scale(150), Scale(200)] {
            for screen in [(640, 480), (800, 600), (1024, 768), (1920, 1080), (3840, 2160)] {
                for choices in [false, true] {
                    let board = board(3, choices);
                    let layout = layout(&board.banners, screen, 34, scale);
                    let m = scale.px(panel::MARGIN);
                    assert!(!layout.cards.is_empty(), "{scale:?} {screen:?}: at least one fits");
                    // The newest at the bottom, right above the taskbar.
                    let (last_id, last) = *layout.cards.last().unwrap();
                    assert_eq!(last_id, board.banners.last().unwrap().notice.id);
                    assert_eq!(last.bottom, screen.1 - 34 - m, "{scale:?} {screen:?}");
                    for (_, card) in &layout.cards {
                        assert!(card.left >= m && card.right == screen.0 - m && card.top >= m, "{scale:?} {screen:?}: {card:?}");
                    }
                    for pair in layout.cards.windows(2) {
                        assert_eq!(pair[1].1.top - pair[0].1.bottom, scale.px(8), "a gap between cards");
                    }
                    // Every part inside its card.
                    for item in &layout.items {
                        let card = layout.rect(item.id.notice()).unwrap();
                        assert!(item.rect.left >= card.left && item.rect.right <= card.right && item.rect.top >= card.top && item.rect.bottom <= card.bottom, "{scale:?} {screen:?}: {item:?} in {card:?}");
                    }
                }
            }
        }
        // Three at 100 % on 1024x768: all of them.
        assert_eq!(layout(&board(3, true).banners, (1024, 768), 34, Scale(100)).cards.len(), 3);
        // A screen too small for three at 200 %: those that fit, the
        // newest kept.
        let small = layout(&board(3, true).banners, (640, 480), 34, Scale(200));
        assert!(small.cards.len() < 3);
    }

    #[test]
    fn a_card_grows_with_its_text_and_buttons_and_text_is_two_lines_at_most() {
        let short = Notice::new(App::program("a.exe"), "Hi", "Short");
        let long = Notice::new(App::program("a.exe"), "Hi", &"word ".repeat(80));
        let buttons = short.clone().choice("Open", Action::Nothing);
        let s = Scale(100);
        assert!(height(&long, 364, s) > height(&short, 364, s));
        assert_eq!(height(&long, 364, s), height(&short, 364, s) + s.px(LINE), "two lines at most");
        assert_eq!(height(&buttons, 364, s), height(&short, 364, s) + s.px(GAP + BUTTON_H));
        assert_eq!(height(&short, 364, Scale(200)), 2 * height(&short, 364, s), "twice at 200 %");
    }

    #[test]
    fn the_keyboard_goes_through_each_cards_parts_and_a_screen_reader_hears_them() {
        let board = board(2, true);
        let layout = layout(&board.banners, (1024, 768), 34, Scale(100));
        let first = board.banners[0].notice.id;
        let mut focus = Focus::first(&layout.items);
        assert_eq!(focus.id, Some(Id::Body(first)));
        assert_eq!(panel::describe(focus.item(&layout.items).unwrap()), "TRAYW: Title 0. A line of text that may well need to wrap onto a second line in the card, button, notification");
        let order: Vec<Id> = (0..4)
            .map(|_| {
                panel::key(&layout.items, &mut focus, Key::Tab, Default::default());
                focus.id.unwrap()
            })
            .collect();
        assert_eq!(order, [Id::Close(first), Id::Choice(first, 0), Id::Choice(first, 1), Id::Body(board.banners[1].notice.id)]);
        assert_eq!(panel::describe(&layout.items[1]), "Dismiss, button");
        assert_eq!(panel::describe(&layout.items[2]), "Open, button");
    }

    #[test]
    fn a_picture_shows_under_the_text_its_shape_kept_and_the_card_grows_for_it() {
        let picture = crate::win32::icon::IconImage { width: 400, height: 100, pixels: vec![Some(0x123456); 400 * 100] };
        let plain = Notice::new(App::screenshots(), "Screenshot saved", "Copied too").choice("Copy", Action::Nothing);
        let with = plain.clone().picture(picture);
        let s = Scale(100);
        let text_w = 364 - s.px(PAD + ICON + PAD + PAD);
        // As wide as the text, its height by its shape (under 120).
        assert_eq!(picture_size(&with, text_w, s), Some((text_w, 100 * text_w / 400)));
        assert_eq!(height(&with, 364, s), height(&plain, 364, s) + 100 * text_w / 400 + s.px(GAP));
        // A tall one is cut to 120 high, its width by its shape.
        let tall = plain.clone().picture(crate::win32::icon::IconImage { width: 50, height: 500, pixels: vec![None; 50 * 500] });
        assert_eq!(picture_size(&tall, text_w, s), Some((12, 120)));
        assert_eq!(picture_size(&tall, text_w, Scale(200)), Some((24, 240)));
        // The picture sits inside the card, under the text, above the buttons.
        let mut board = Board::default();
        board.post(with, Route::Banner { sound: false });
        board.tick(crate::shell::now(), 5, true);
        for scale in [Scale(100), Scale(150), Scale(200)] {
            let layout = layout(&board.banners, (1920, 1080), 34, scale);
            let card = layout.cards[0].1;
            let rect = picture_rect(&board.banners[0].notice, card, scale).unwrap();
            let button = layout.items.iter().find(|i| matches!(i.id, Id::Choice(..))).unwrap().rect;
            assert!(rect.left > card.left && rect.right <= card.right && rect.top > card.top, "{scale:?}");
            assert!(rect.bottom <= button.top, "{scale:?}: {rect:?} above {button:?}");
        }
    }

    #[test]
    fn a_click_finds_the_button_or_the_close_or_else_the_card() {
        let board = board(1, true);
        let layout = layout(&board.banners, (1024, 768), 34, Scale(150));
        let id = board.banners[0].notice.id;
        let mid = |r: Rect| (r.left + r.width() / 2, r.top + r.height() / 2);
        for item in &layout.items {
            let (x, y) = mid(item.rect);
            if !matches!(item.id, Id::Body(_)) {
                assert_eq!(layout.part_at(x, y), Some(item.id));
            }
        }
        let card = layout.rect(id).unwrap();
        assert_eq!(layout.part_at(card.left + 4, card.top + 30), Some(Id::Body(id)));
        assert_eq!(layout.part_at(card.left - 4, card.top + 30), None);
    }
}
