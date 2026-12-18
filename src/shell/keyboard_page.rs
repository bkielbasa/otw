//! Settings → Keyboard (#505): the user's keyboard layouts in their order
//! (the first is the one they start with), adding (one picked with < and
//! >, #693), removing and ordering them, and the keys that switch: Win+Space always, Left Alt+Shift and
//! Ctrl+Shift as chosen, and a layout for each app window or one for all.
//!
//! Keys: Tab and Shift+Tab go through the buttons and switches, the
//! arrows to the nearest one; Space or Enter presses. Until one has the
//! keyboard, Up and Down are the window's (the sections), as on the other
//! pages. Each button says which layout it is for ("Move Polish
//! (Programmers) up"), so a screen reader needs nothing more.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::layouts::{self, Prefs};
use super::panel::{self, Focus, Item, KeyAct, Role, Scale};
use super::glyphs::Draw;
use super::{fit, form, Key, Mods, Shell};
use crate::win32::gfx::Rect;
use crate::win32::kbdlayout;
use crate::win32::theme;
use crate::win32::user::Painter;

const ROW_H: i32 = 34;
const SWITCH_W: i32 = 120;

/// What the page asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// The user's choices, changed.
    Changed(Prefs),
}

/// The page's parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// A layout of the user's (its HKL): the row, and its buttons.
    Row(u32),
    Up(u32),
    Down(u32),
    Remove(u32),
    /// The layout to add, one of those the user has not, chosen with
    /// Prev and Next (#693: too many for a list).
    Other(u32),
    Prev,
    Next,
    Add(u32),
    AltShift,
    CtrlShift,
    PerWindow,
    /// Text: the `n`th.
    Text(u8),
}

pub struct Page {
    pub rect: Rect,
    pub prefs: Prefs,
    pub focus: Focus<Part>,
    /// The layout "Add a layout" shows (its HKL); the first of the others
    /// when it is none of them.
    pub pick: Option<u32>,
}

impl Page {
    pub fn new(rect: Rect, prefs: Prefs) -> Self {
        Self { rect, prefs, focus: Focus::default(), pick: None }
    }

    /// The layouts to add, and which of them "Add a layout" shows.
    fn picked(&self) -> (Vec<&'static kbdlayout::Layout>, usize) {
        let others = self.prefs.others();
        let at = others.iter().position(|l| Some(l.hkl()) == self.pick).unwrap_or(0);
        (others, at)
    }

    /// The page's parts, where they are, in reading order.
    pub fn items(&self) -> Vec<Item<Part>> {
        let r = self.rect;
        let (left, right) = (r.left + 18, r.right - 18);
        let mut items = Vec::new();
        let mut texts = 0u8;
        let mut text = |items: &mut Vec<Item<Part>>, rect: Rect, words: &str| {
            items.push(Item::new(Part::Text(texts), rect, Role::Text, words, ""));
            texts += 1;
        };
        let mut y = r.top + 58;
        text(&mut items, Rect::sized(left, y, right - left, 18), "Your keyboard layouts (you start with the first)");
        y += 22;
        let count = self.prefs.layouts.len();
        for (index, &hkl) in self.prefs.layouts.iter().enumerate() {
            let layout = kbdlayout::of(hkl);
            let row = Rect::sized(left, y, right - left, ROW_H);
            items.push(Item::new(Part::Row(hkl), row, Role::Text, format!("{}, {}", layout.name, layout.language), format!("{} of {count}", index + 1)));
            let button_y = y + (ROW_H - form::BUTTON_H) / 2;
            let remove = Rect::sized(right - 76, button_y, 76, form::BUTTON_H);
            let down = Rect::sized(remove.left - 6 - 64, button_y, 64, form::BUTTON_H);
            let up = Rect::sized(down.left - 6 - 56, button_y, 56, form::BUTTON_H);
            items.push(Item::new(Part::Up(hkl), up, Role::Button, format!("Move {} up", layout.name), "").disabled(index == 0));
            items.push(Item::new(Part::Down(hkl), down, Role::Button, format!("Move {} down", layout.name), "").disabled(index + 1 == count));
            items.push(Item::new(Part::Remove(hkl), remove, Role::Button, format!("Remove {}", layout.name), "").disabled(count < 2));
            y += ROW_H + 2;
        }
        y += 10;
        text(&mut items, Rect::sized(left, y, right - left, 18), "Add a layout");
        y += 22;
        let (others, at) = self.picked();
        if let Some(layout) = others.get(at) {
            let hkl = layout.hkl();
            let button_y = y + (ROW_H - form::BUTTON_H) / 2;
            let prev = Rect::sized(left, button_y, 36, form::BUTTON_H);
            let add = Rect::sized(right - 76, button_y, 76, form::BUTTON_H);
            let next = Rect::sized(add.left - 6 - 36, button_y, 36, form::BUTTON_H);
            let row = Rect::new(prev.right + 8, y, next.left - 8, y + ROW_H);
            items.push(Item::new(Part::Prev, prev, Role::Button, "Previous layout to add", ""));
            items.push(Item::new(Part::Other(hkl), row, Role::Text, format!("{}, {}", layout.name, layout.language), format!("{} of {}", at + 1, others.len())));
            items.push(Item::new(Part::Next, next, Role::Button, "Next layout to add", ""));
            items.push(Item::new(Part::Add(hkl), add, Role::Button, format!("Add {}", layout.name), ""));
            y += ROW_H + 2;
        } else {
            text(&mut items, Rect::sized(left, y, right - left, 18), "Every layout OTW has is added.");
            y += 22;
        }
        y += 10;
        text(&mut items, Rect::sized(left, y, right - left, 18), "Switching");
        y += 22;
        text(&mut items, Rect::sized(left, y, right - left, 18), "Windows logo key + Space: the next layout (with Shift, the one before).");
        y += 26;
        let on = |b: bool| if b { "On" } else { "Off" };
        for (part, name, value) in [
            (Part::AltShift, "Left Alt + Shift switches layouts", self.prefs.alt_shift),
            (Part::CtrlShift, "Ctrl + Shift switches layouts", self.prefs.ctrl_shift),
            (Part::PerWindow, "A different layout for each app window", self.prefs.per_window),
        ] {
            items.push(Item::new(part, Rect::sized(right - SWITCH_W, y, SWITCH_W, 24), Role::Switch, name, on(value)));
            y += 32;
        }
        items
    }

    /// What pressing `part` does.
    fn activate(&mut self, part: Part) -> Outcome {
        if let Part::Prev | Part::Next = part {
            let (others, at) = self.picked();
            if others.is_empty() {
                return Outcome::Nothing;
            }
            let n = others.len();
            self.pick = Some(others[if part == Part::Next { (at + 1) % n } else { (at + n - 1) % n }].hkl());
            return Outcome::Redraw;
        }
        let mut prefs = self.prefs.clone();
        let (changed, then) = match part {
            Part::Up(hkl) => (prefs.shift(hkl, -1), Part::Up(hkl)),
            Part::Down(hkl) => (prefs.shift(hkl, 1), Part::Down(hkl)),
            // The keyboard follows the layout to its new list.
            Part::Remove(hkl) => {
                self.pick = Some(hkl);
                (prefs.remove(hkl), Part::Add(hkl))
            }
            Part::Add(hkl) => {
                // "Add a layout" goes on to the next one.
                let (others, at) = self.picked();
                self.pick = others.get(at + 1).or(at.checked_sub(1).and_then(|i| others.get(i))).map(|l| l.hkl());
                (prefs.add(hkl), Part::Remove(hkl))
            }
            Part::AltShift => {
                prefs.alt_shift = !prefs.alt_shift;
                (true, part)
            }
            Part::CtrlShift => {
                prefs.ctrl_shift = !prefs.ctrl_shift;
                (true, part)
            }
            Part::PerWindow => {
                prefs.per_window = !prefs.per_window;
                (true, part)
            }
            Part::Row(_) | Part::Other(_) | Part::Text(_) | Part::Prev | Part::Next => (false, part),
        };
        if !changed {
            return Outcome::Nothing;
        }
        self.prefs = prefs.clone();
        if self.focus.id.is_some() {
            self.focus.id = Some(then);
            let items = self.items();
            self.focus.settle(&items);
        }
        Outcome::Changed(prefs)
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        let items = self.items();
        let Some(part) = panel::hit(&items, x, y) else {
            return Outcome::Nothing;
        };
        if !items.iter().any(|i| i.id == part && i.enabled) {
            return Outcome::Nothing;
        }
        self.focus = Focus { id: Some(part), ring: false };
        self.activate(part)
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        // The window's: the sections until the page has the keyboard,
        // Esc always.
        if key == Key::Escape || (self.focus.id.is_none() && matches!(key, Key::Up | Key::Down)) {
            return Outcome::Nothing;
        }
        let items = self.items();
        match panel::key(&items, &mut self.focus, key, mods) {
            KeyAct::Moved => Outcome::Redraw,
            KeyAct::Activate(part) => self.activate(part),
            _ => Outcome::Nothing,
        }
    }

    /// What a screen reader says for what has the keyboard.
    pub fn spoken(&self) -> Option<String> {
        let items = self.items();
        self.focus.item(&items).map(panel::describe)
    }

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        let s = Scale::NORMAL;
        p.fill(r, theme::SURFACE);
        let (left, right) = (r.left + 18, r.right - 18);
        p.utext(left, r.top + 14, "Keyboard", theme::TEXT, true);
        p.utext(left, r.top + 32, &fit("Your keyboard layouts, and the keys that switch between them.", right - left), theme::TEXT_DIM, false);
        let items = self.items();
        let focused = self.focus.ring.then_some(self.focus.id).flatten();
        let list = &self.prefs.layouts;
        for item in &items {
            let ir = item.rect;
            match item.id {
                Part::Row(hkl) => {
                    theme::rounded_box(p, ir, 6, theme::WELL, theme::BORDER);
                    let room = Rect::new(ir.left, ir.top, ir.right - 220, ir.bottom);
                    layouts::paint_row(p, room, list, hkl, false, s);
                }
                Part::Other(hkl) => {
                    theme::rounded_box(p, ir, 6, theme::WELL, theme::BORDER);
                    layouts::paint_row(p, ir, &[hkl], hkl, false, s);
                }
                Part::Up(_) | Part::Down(_) | Part::Remove(_) | Part::Add(_) | Part::Prev | Part::Next => {
                    let label = match item.id {
                        Part::Up(_) => "Up",
                        Part::Down(_) => "Down",
                        Part::Remove(_) => "Remove",
                        Part::Prev => "<",
                        Part::Next => ">",
                        _ => "Add",
                    };
                    form::button(p, ir, label, false, item.enabled);
                }
                Part::AltShift | Part::CtrlShift | Part::PerWindow => {
                    let words = ir.left - 10 - left;
                    p.utext(left, ir.top + 5, &fit(&item.name, words), theme::TEXT, false);
                    panel::switch(p, ir, item.state == "On", true, &item.state, s);
                }
                Part::Text(_) => {
                    let heading = !item.name.ends_with('.');
                    p.utext(ir.left, ir.top, &item.name, if heading { theme::TEXT } else { theme::TEXT_DIM }, heading);
                }
            }
        }
        if let Some(item) = items.iter().find(|i| Some(i.id) == focused) {
            panel::ring(p, item.rect, s);
        }
    }
}

impl Shell {
    /// The Keyboard page, made or brought up to date.
    pub(super) fn show_keyboard_page(&mut self) {
        let prefs = self.layouts.prefs.clone();
        let Some(window) = self.settings.as_mut() else { return };
        match &mut window.keyboard {
            Some(page) => page.prefs = prefs,
            None => window.keyboard = Some(Page::new(window.content_rect(), prefs)),
        }
    }

    pub(super) fn keyboard_page_outcome(&mut self, outcome: Outcome) {
        if let Outcome::Changed(prefs) = outcome {
            self.set_layout_prefs(prefs);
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
    use kbdlayout::{GERMAN, HKL_US, POLISH};

    fn center(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    fn page() -> Page {
        Page::new(Rect::sized(200, 50, 640, 530), Prefs { layouts: vec![HKL_US, POLISH.hkl()], ..Prefs::default() })
    }

    fn rect(page: &Page, part: Part) -> Rect {
        page.items().into_iter().find(|i| i.id == part).unwrap_or_else(|| panic!("{part:?}")).rect
    }

    #[test]
    fn layouts_are_added_ordered_and_removed_by_mouse() {
        let mut page = page();
        page.pick = Some(GERMAN.hkl());
        let (x, y) = center(rect(&page, Part::Add(GERMAN.hkl())));
        let Outcome::Changed(prefs) = page.click(x, y) else { panic!("added") };
        assert_eq!(prefs.layouts, vec![HKL_US, POLISH.hkl(), GERMAN.hkl()]);
        let (x, y) = center(rect(&page, Part::Up(GERMAN.hkl())));
        assert!(matches!(page.click(x, y), Outcome::Changed(_)));
        assert_eq!(page.prefs.layouts, vec![HKL_US, GERMAN.hkl(), POLISH.hkl()]);
        // The first's Up and the last's Down do nothing.
        let (x, y) = center(rect(&page, Part::Up(HKL_US)));
        assert_eq!(page.click(x, y), Outcome::Nothing);
        let (x, y) = center(rect(&page, Part::Remove(HKL_US)));
        assert!(matches!(page.click(x, y), Outcome::Changed(_)));
        let (x, y) = center(rect(&page, Part::Remove(GERMAN.hkl())));
        page.click(x, y);
        assert_eq!(page.prefs.layouts, vec![POLISH.hkl()]);
        // The last one cannot go, and says so.
        let item = page.items().into_iter().find(|i| i.id == Part::Remove(POLISH.hkl())).unwrap();
        assert!(!item.enabled);
        assert_eq!(panel::describe(&item), "Remove Polish (Programmers), button, unavailable");
        let (x, y) = center(item.rect);
        assert_eq!(page.click(x, y), Outcome::Nothing);
    }

    #[test]
    fn everything_is_reached_by_the_keyboard_and_says_what_it_is_for() {
        let mut page = page();
        let none = Mods::default();
        // Up and Down are the window's until the page has the keyboard.
        assert_eq!(page.key(Key::Down, none), Outcome::Nothing);
        assert_eq!(page.key(Key::Tab, none), Outcome::Redraw);
        assert_eq!(page.spoken().as_deref(), Some("Move US up, button, unavailable"));
        page.key(Key::Tab, none);
        assert_eq!(page.spoken().as_deref(), Some("Move US down, button"));
        assert!(matches!(page.key(Key::Enter, none), Outcome::Changed(_)));
        assert_eq!(page.prefs.layouts, vec![POLISH.hkl(), HKL_US]);
        // Remove Polish: the keyboard follows it to Add.
        page.focus.id = Some(Part::Remove(POLISH.hkl()));
        assert!(matches!(page.key(Key::Char(' '), none), Outcome::Changed(_)));
        assert_eq!(page.spoken().as_deref(), Some("Add Polish (Programmers), button"));
        assert!(matches!(page.key(Key::Enter, none), Outcome::Changed(_)));
        assert_eq!(page.spoken().as_deref(), Some("Remove Polish (Programmers), button"));
        // The switches, at the end; Shift+Tab from the start goes there.
        page.focus.id = None;
        page.key(Key::Tab, Mods { shift: true, ..none });
        assert_eq!(page.spoken().as_deref(), Some("A different layout for each app window, switch, Off"));
        let Outcome::Changed(prefs) = page.key(Key::Enter, none) else { panic!("switched") };
        assert!(prefs.per_window);
        assert_eq!(page.spoken().as_deref(), Some("A different layout for each app window, switch, On"));
        page.key(Key::Up, none);
        page.key(Key::Up, none);
        assert_eq!(page.spoken().as_deref(), Some("Left Alt + Shift switches layouts, switch, On"));
        assert_eq!(page.key(Key::Escape, none), Outcome::Nothing, "the window's");
    }

    #[test]
    fn the_layout_to_add_is_picked_with_previous_and_next() {
        // #693: one row however many layouts OTW has: < the layout > Add.
        let mut page = page();
        let others = page.prefs.others();
        let shown = |page: &Page| page.items().into_iter().find(|i| matches!(i.id, Part::Other(_))).map(|i| panel::describe(&i));
        assert_eq!(shown(&page), Some(format!("United Kingdom, English (United Kingdom), text, 1 of {}", others.len())));
        let (x, y) = center(rect(&page, Part::Next));
        assert_eq!(page.click(x, y), Outcome::Redraw);
        assert!(rect(&page, Part::Add(others[1].hkl())).width() > 0);
        let (x, y) = center(rect(&page, Part::Prev));
        page.click(x, y);
        page.click(x, y);
        assert_eq!(page.pick, Some(others.last().unwrap().hkl()), "round");
        // Adding it shows the next one (here: the one before, it was last).
        let last = others.last().unwrap().hkl();
        let (x, y) = center(rect(&page, Part::Add(last)));
        let Outcome::Changed(prefs) = page.click(x, y) else { panic!("added") };
        assert_eq!(prefs.layouts.last(), Some(&last));
        assert_eq!(page.pick, Some(others[others.len() - 2].hkl()));
        // Every layout added: none to pick, and it still fits.
        page.prefs.layouts = kbdlayout::LAYOUTS.iter().take(6).map(|l| l.hkl()).collect();
        let mut all = page.prefs.clone();
        all.layouts = kbdlayout::LAYOUTS.iter().map(|l| l.hkl()).collect();
        let full = Page::new(page.rect, all);
        assert!(!full.items().iter().any(|i| matches!(i.id, Part::Add(_) | Part::Prev | Part::Next)));
        assert!(page.items().iter().all(|i| i.rect.bottom <= page.rect.bottom), "six layouts fit");
    }

    #[test]
    fn it_fits_the_window_and_paints() {
        let page = page();
        let items = page.items();
        assert!(items.iter().all(|i| i.rect.right <= page.rect.right && i.rect.bottom <= page.rect.bottom), "inside");
        let mut surface = crate::win32::gfx::Surface::new(1024, 700, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        page.paint(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0 });
        assert_eq!(surface.get(page.rect.left + 2, page.rect.top + 2), Some(theme::SURFACE));
    }
}
