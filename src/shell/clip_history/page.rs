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
use crate::shell::screenshots::Prefs;
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

const SWITCH_W: i32 = 120;
const SAVE_HINT: &str = "A screenshot is copied, and also saved in Pictures\\Screenshots.";
const OVERLAY_HINT: &str = "Off: Print Screen copies the whole screen at once.";

/// What the page asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Clipboard history on or off.
    Turn(bool),
    /// Clear the clipboard and every unpinned item.
    Clear,
    /// The screenshots' choices, one of them turned (#2442).
    Screenshots(Prefs),
}

pub struct Page {
    pub rect: Rect,
    pub on: bool,
    /// Items kept now, and how many are pinned.
    pub kept: (usize, usize),
    /// 0: the switch, 1: Clear, 2: save screenshots, 3: Print Screen
    /// opens the capture bar.
    pub focus: usize,
    /// What Clear did ("Cleared").
    pub note: Option<String>,
    /// The screenshots' choices (#2442): what is copied is also saved,
    /// and what Print Screen does.
    pub shots: Prefs,
}

/// The parts Tab goes through.
const STOPS: usize = 4;

impl Page {
    pub fn new(rect: Rect, on: bool, kept: (usize, usize)) -> Self {
        Self { rect, on, kept, focus: 0, note: None, shots: Prefs::default() }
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

    /// "Save screenshots" (#2442).
    pub fn save_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - SWITCH_W, self.rect.top + 240, SWITCH_W, 24)
    }

    /// "Print Screen opens the capture bar" (#2442).
    pub fn overlay_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - SWITCH_W, self.rect.top + 286, SWITCH_W, 24)
    }

    /// The choices with the switch at `focus` (2 or 3) turned.
    fn shots_turned(&self, focus: usize) -> Outcome {
        Outcome::Screenshots(match focus {
            2 => Prefs { save: !self.shots.save, ..self.shots },
            _ => Prefs { overlay: !self.shots.overlay, ..self.shots },
        })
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
        for (focus, rect) in [(2, self.save_rect()), (3, self.overlay_rect())] {
            if rect.contains(x, y) {
                self.focus = focus;
                return self.shots_turned(focus);
            }
        }
        Outcome::Nothing
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        match key {
            Key::Tab => {
                let at = self.focus.min(STOPS - 1);
                self.focus = if mods.shift { (at + STOPS - 1) % STOPS } else { (at + 1) % STOPS };
                Outcome::Redraw
            }
            Key::Char(' ') | Key::Enter if self.focus == 0 => Outcome::Turn(!self.on),
            Key::Char(' ') | Key::Enter if self.focus == 1 => Outcome::Clear,
            Key::Char(' ') | Key::Enter => self.shots_turned(self.focus),
            _ => Outcome::Nothing,
        }
    }

    /// What a screen reader says for what has the keyboard.
    pub fn spoken(&self) -> String {
        let state = |on: bool| if on { "On" } else { "Off" };
        match self.focus {
            0 => format!("Clipboard history, switch, {}. Press Windows logo key plus V to see it.", state(self.on)),
            1 => {
                let note = self.note.as_ref().map(|n| format!(", {n}")).unwrap_or_default();
                format!("Clear clipboard data, button{note}")
            }
            2 => format!("Save screenshots, switch, {}. {}", state(self.shots.save), SAVE_HINT),
            _ => format!("Print Screen opens the capture bar, switch, {}. {}", state(self.shots.overlay), OVERLAY_HINT),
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
        if let Some(note) = &self.note {
            form::note(p, left, clear.bottom + 8, width, note, false);
        }
        // Screenshots (#2442): they go to the clipboard, and what else.
        let save = self.save_rect();
        p.hline(left, r.right - 18, save.top - 42, theme::border());
        p.utext(left, save.top - 30, "Screenshots", theme::text(), true);
        for (focus, rect, on, name, hint) in [(2, save, self.shots.save, "Save screenshots", SAVE_HINT), (3, self.overlay_rect(), self.shots.overlay, "Print Screen opens the capture bar", OVERLAY_HINT)] {
            let words = rect.left - 10 - left;
            p.utext(left, rect.top - 4, name, theme::text(), false);
            p.utext(left, rect.top + 12, &fit(hint, words), theme::text_dim(), false);
            panel::switch(p, rect, on, true, if on { "On" } else { "Off" }, Scale::NORMAL);
            if self.focus == focus {
                panel::ring(p, rect, Scale::NORMAL);
            }
        }
        let mut y = self.overlay_rect().bottom + 16;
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
        let back = Mods { shift: true, ..Mods::default() };
        page.key(Key::Tab, back);
        assert_eq!(page.spoken(), "Clipboard history, switch, Off. Press Windows logo key plus V to see it.");
        assert_eq!(page.key(Key::Char(' '), Mods::default()), Outcome::Turn(true));
        page.key(Key::Tab, Mods::default());
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Clear);
        // The screenshots' switches (#2442): after Clear, each turns its
        // own choice; Tab goes round to the first, Shift+Tab back.
        page.key(Key::Tab, Mods::default());
        assert_eq!(page.spoken(), "Save screenshots, switch, On. A screenshot is copied, and also saved in Pictures\\Screenshots.");
        assert_eq!(page.key(Key::Char(' '), Mods::default()), Outcome::Screenshots(Prefs { save: false, overlay: true }));
        page.key(Key::Tab, Mods::default());
        assert_eq!(page.spoken(), "Print Screen opens the capture bar, switch, On. Off: Print Screen copies the whole screen at once.");
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Screenshots(Prefs { save: true, overlay: false }));
        page.key(Key::Tab, Mods::default());
        assert_eq!(page.focus, 0);
        page.key(Key::Tab, back);
        assert_eq!(page.focus, 3);
        page.shots = Prefs { save: false, overlay: false };
        let (x, y) = center(page.save_rect());
        assert_eq!(page.click(x, y), Outcome::Screenshots(Prefs { save: true, overlay: false }));
        assert_eq!(page.focus, 2);
        let (x, y) = center(page.overlay_rect());
        assert_eq!(page.click(x, y), Outcome::Screenshots(Prefs { save: false, overlay: true }));
        // Laid out one under the other, clear of Clear and inside the page.
        assert!(page.clear_rect().bottom < page.save_rect().top - 42 && page.save_rect().bottom < page.overlay_rect().top && page.overlay_rect().bottom < page.rect.bottom);
        assert_eq!(page.key(Key::Up, Mods::default()), Outcome::Nothing, "the window's");
        let mut surface = crate::win32::gfx::Surface::new(1024, 700, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        page.note = Some("Cleared".into());
        page.on = true;
        page.paint(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() });
        assert_eq!(surface.get(page.rect.left + 2, page.rect.top + 2), Some(theme::surface()));
    }
}
