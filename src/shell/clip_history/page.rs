//! Settings → Clipboard, as Windows 11's System → Clipboard: the
//! clipboard history's switch, "Clear clipboard data", and what is kept
//! and what never is.
//!
//! Keys: Tab and Shift+Tab go between the switch and Clear; Space or
//! Enter turns or presses the one with the keyboard; Up and Down are the
//! window's (the sections), as on the other pages.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::Draw;

use super::super::panel::{self, Scale};
use super::super::{fit, form, Key, Mods};
use super::model::{MAX_ITEMS, MAX_PINNED};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

const SWITCH_W: i32 = 120;

/// What the page asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Clipboard history on or off.
    Turn(bool),
    /// Clear the clipboard and every unpinned item.
    Clear,
}

pub struct Page {
    pub rect: Rect,
    pub on: bool,
    /// Items kept now, and how many are pinned.
    pub kept: (usize, usize),
    /// 0: the switch, 1: Clear.
    pub focus: usize,
    /// What Clear did ("Cleared").
    pub note: Option<String>,
}

impl Page {
    pub fn new(rect: Rect, on: bool, kept: (usize, usize)) -> Self {
        Self { rect, on, kept, focus: 0, note: None }
    }

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    pub fn switch_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - SWITCH_W, self.rect.top + 68, SWITCH_W, 24)
    }

    pub fn clear_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - 90, self.rect.top + 142, 90, form::BUTTON_H)
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        if self.switch_rect().contains(x, y) {
            self.focus = 0;
            return Outcome::Turn(!self.on);
        }
        if self.clear_rect().contains(x, y) {
            self.focus = 1;
            return Outcome::Clear;
        }
        Outcome::Nothing
    }

    pub fn key(&mut self, key: Key, _mods: Mods) -> Outcome {
        match key {
            Key::Tab => {
                self.focus = 1 - self.focus.min(1);
                Outcome::Redraw
            }
            Key::Char(' ') | Key::Enter if self.focus == 0 => Outcome::Turn(!self.on),
            Key::Char(' ') | Key::Enter => Outcome::Clear,
            _ => Outcome::Nothing,
        }
    }

    /// What a screen reader says for what has the keyboard.
    pub fn spoken(&self) -> String {
        match self.focus {
            0 => format!("Clipboard history, switch, {}. Press Windows logo key plus V to see it.", if self.on { "On" } else { "Off" }),
            _ => {
                let note = self.note.as_ref().map(|n| format!(", {n}")).unwrap_or_default();
                format!("Clear clipboard data, button{note}")
            }
        }
    }

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let left = self.left();
        let top = r.top + 14;
        let width = r.right - 18 - left;
        p.utext(left, top, "Clipboard", theme::text(), true);
        p.utext(left, top + 18, &fit("Clipboard history (Win+V), and clearing what was copied.", width), theme::text_dim(), false);
        let switch = self.switch_rect();
        let words = switch.left - 10 - left;
        p.utext(left, switch.top - 4, "Clipboard history", theme::text(), false);
        p.utext(left, switch.top + 12, &fit("Keep what you copy, to paste it again later. Press Win+V to see it.", words), theme::text_dim(), false);
        panel::switch(p, switch, self.on, true, if self.on { "On" } else { "Off" }, Scale::NORMAL);
        if self.focus == 0 {
            panel::ring(p, switch, Scale::NORMAL);
        }
        let clear = self.clear_rect();
        let words = clear.left - 10 - left;
        p.utext(left, clear.top - 4, "Clear clipboard data", theme::text(), false);
        p.utext(left, clear.top + 12, &fit("Clear what is on the clipboard and every item not pinned.", words), theme::text_dim(), false);
        form::button(p, clear, "Clear", false, true);
        if self.focus == 1 {
            panel::ring(p, clear, Scale::NORMAL);
        }
        let mut y = clear.bottom + 14;
        if let Some(note) = &self.note {
            form::note(p, left, y, width, note, false);
            y += 20;
        }
        y += 8;
        p.hline(left, r.right - 18, y, theme::border());
        y += 12;
        p.utext(left, y, "What is kept", theme::text(), true);
        y += 20;
        let (items, pinned) = self.kept;
        let lines = [
            if self.on { format!("Now: {items} item{}, {pinned} of them pinned.", if items == 1 { "" } else { "s" }) } else { String::from("Nothing, while clipboard history is off.") },
            format!("The last {MAX_ITEMS} copies (text, pictures, files), up to 4 MB each; up to {MAX_PINNED} pinned."),
            String::from("Pinned items are kept when you restart or log off; the rest are cleared."),
            String::from("Copies a program marks private, such as a password manager's, are never kept."),
            String::from("Nothing you copy leaves this computer."),
        ];
        for line in lines {
            for piece in panel::wrap(&line, width, panel::TEXT, Scale::NORMAL) {
                p.utext(left, y, &piece, theme::text_dim(), false);
                y += 17;
            }
            y += 3;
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

    fn center(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    #[test]
    fn the_switch_and_clear_by_mouse_and_keyboard() {
        let mut page = Page::new(Rect::sized(200, 50, 600, 420), false, (0, 0));
        let (x, y) = center(page.switch_rect());
        assert_eq!(page.click(x, y), Outcome::Turn(true));
        let (x, y) = center(page.clear_rect());
        assert_eq!(page.click(x, y), Outcome::Clear);
        assert_eq!(page.focus, 1);
        assert_eq!(page.spoken(), "Clear clipboard data, button");
        page.key(Key::Tab, Mods::default());
        assert_eq!(page.spoken(), "Clipboard history, switch, Off. Press Windows logo key plus V to see it.");
        assert_eq!(page.key(Key::Char(' '), Mods::default()), Outcome::Turn(true));
        page.key(Key::Tab, Mods { shift: true, ..Mods::default() });
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Clear);
        assert_eq!(page.key(Key::Up, Mods::default()), Outcome::Nothing, "the window's");
        let mut surface = crate::win32::gfx::Surface::new(1024, 700, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        page.note = Some("Cleared".into());
        page.on = true;
        page.paint(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() });
        assert_eq!(surface.get(page.rect.left + 2, page.rect.top + 2), Some(theme::surface()));
    }
}
