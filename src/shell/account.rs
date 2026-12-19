//! The "Your account" page of the Settings window: who is logged on, the
//! account's type, and changing one's own password (the current one
//! first, then the new one twice). Anyone may change their own password;
//! no administrator is asked.
//!
//! The page changes nothing itself: Change password gives an [`Outcome`]
//! the shell checks against the account store ([`change_own_password`]).
//! Layout and behaviour are plain functions of its state; drawing is last.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::{fit, paint_edit_box, Edit, Key, Mods};
use crate::win32::gfx::Rect;
use crate::win32::security::accounts::Accounts;
use crate::win32::theme;
use crate::win32::user::Painter;

const FIELD_H: i32 = 23;
const BUTTON_H: i32 = 23;
const PICTURE: i32 = 56;

/// What a click or key asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Change the password from `old` to `new`.
    ChangePassword { old: String, new: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Field(usize),
    Change,
}

pub struct Page {
    pub rect: Rect,
    pub name: String,
    pub admin: bool,
    /// Current password, new password, the new one again.
    pub fields: [Edit; 3],
    pub focus: usize,
    pub error: Option<String>,
    /// What the last change did.
    pub done: Option<String>,
}

/// Change `name`'s password from `old` to `new` in `accounts` (`salt` for
/// the new one): only with the right current password.
pub fn change_own_password(accounts: &mut Accounts, name: &str, old: &str, new: &str, salt: &[u8]) -> Result<(), String> {
    if accounts.verify(name, old).is_none() {
        return Err("The current password is not right.".into());
    }
    accounts.set_password(name, new, salt).map_err(|e| e.to_string())
}

impl Page {
    pub fn new(rect: Rect, name: &str, admin: bool) -> Self {
        Self { rect, name: name.into(), admin, fields: [Edit::secret(), Edit::secret(), Edit::secret()], focus: 0, error: None, done: None }
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn top(&self) -> i32 {
        self.rect.top + 14
    }

    pub fn picture_rect(&self) -> Rect {
        Rect::sized(self.left(), self.top() + 44, PICTURE, PICTURE)
    }

    fn form_top(&self) -> i32 {
        self.picture_rect().bottom + 30
    }

    pub fn field_rect(&self, index: usize) -> Rect {
        let x = self.left() + 170;
        let top = self.form_top() + 26 + index as i32 * (FIELD_H + 8);
        Rect::new(x, top, (x + 300).min(self.rect.right - 18), top + FIELD_H)
    }

    pub fn change_rect(&self) -> Rect {
        let last = self.field_rect(2);
        Rect::sized(last.left, last.bottom + 14, 150, BUTTON_H)
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if let Some(index) = (0..3).find(|&i| self.field_rect(i).contains(x, y)) {
            return Some(Hit::Field(index));
        }
        self.change_rect().contains(x, y).then_some(Hit::Change)
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    /// Change password: the new one typed the same twice, then the shell's
    /// turn.
    pub fn submit(&mut self) -> Outcome {
        self.done = None;
        if self.fields[1].text != self.fields[2].text {
            self.error = Some("The new passwords do not match. Type them again.".into());
            return Outcome::Redraw;
        }
        Outcome::ChangePassword { old: self.fields[0].text.clone(), new: self.fields[1].text.clone() }
    }

    /// The shell made the change (or not, and why).
    pub fn finish(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.fields = [Edit::secret(), Edit::secret(), Edit::secret()];
                self.focus = 0;
                self.error = None;
                self.done = Some("Your password was changed.".into());
            }
            Err(why) => {
                self.error = Some(why);
                self.done = None;
            }
        }
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        match self.hit(x, y) {
            None => Outcome::Nothing,
            Some(Hit::Field(index)) => {
                self.focus = index;
                Outcome::Redraw
            }
            Some(Hit::Change) => self.submit(),
        }
    }

    /// The text box that has the keyboard, and where it is.
    pub fn text_box(&self) -> Option<(&Edit, Rect)> {
        self.fields.get(self.focus).map(|edit| (edit, self.field_rect(self.focus)))
    }

    pub fn text_box_mut(&mut self) -> Option<&mut Edit> {
        self.fields.get_mut(self.focus)
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        match key {
            Key::Tab => {
                self.focus = if mods.shift { (self.focus + 2) % 3 } else { (self.focus + 1) % 3 };
                Outcome::Redraw
            }
            Key::Enter => self.submit(),
            key => {
                if self.fields[self.focus].key(key, mods) {
                    self.error = None;
                    Outcome::Redraw
                } else {
                    Outcome::Nothing
                }
            }
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top) = (self.left(), self.top());
        let width = r.right - 18 - left;
        p.utext(left, top, "Your account", theme::text(), true);
        p.utext(left, top + 18, "Who you are on this computer, and your password.", theme::text_dim(), false);
        // No account pictures: the name's first letter on the accent.
        let picture = self.picture_rect();
        theme::rounded(p, picture, PICTURE / 2, theme::accent_strong());
        let initial = String::from(&self.name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default());
        p.utext(picture.left + (PICTURE - glyphs::width(&initial)) / 2, picture.top + (PICTURE - 13) / 2, &initial, 0xFFFFFF, true);
        p.utext(picture.right + 16, picture.top + 12, &fit(&self.name, width - PICTURE - 16), theme::text(), true);
        let kind = if self.admin { "Administrator" } else { "Standard user" };
        p.utext(picture.right + 16, picture.top + 30, kind, theme::text_dim(), false);
        let form = self.form_top();
        p.utext(left, form, "Change your password", theme::text(), true);
        for (index, label) in ["Current password", "New password", "Confirm new password"].iter().enumerate() {
            let rect = self.field_rect(index);
            p.utext(left, rect.top + 5, label, theme::text_dim(), false);
            if self.focus == index {
                paint_edit_box(p, rect, &self.fields[index], false);
            } else {
                theme::rounded_box(p, rect, 3, theme::well(), theme::border());
                p.utext(rect.left + 5, rect.top + (rect.height() - 13) / 2, &self.fields[index].shown(), theme::text(), false);
            }
        }
        let button = self.change_rect();
        theme::rounded(p, button, 4, theme::accent_strong());
        let label = "Change password";
        p.utext(button.left + (button.width() - glyphs::width(label)) / 2, button.top + (button.height() - 13) / 2, label, 0xFFFFFF, false);
        let note_y = button.bottom + 14;
        if let Some(error) = &self.error {
            p.utext(left, note_y, &fit(error, width), theme::error(), false);
        } else if let Some(done) = &self.done {
            p.utext(left, note_y, &fit(done, width), theme::text_dim(), false);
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
    use crate::win32::security::AccountType;

    fn type_text(page: &mut Page, text: &str) {
        for ch in text.chars() {
            page.key(Key::Char(ch), Mods::default());
        }
    }

    fn page() -> Page {
        Page::new(Rect::new(200, 50, 830, 580), "Alice", true)
    }

    #[test]
    fn the_password_changes_only_with_the_current_one() {
        let mut accounts = Accounts::new([1, 2, 3]);
        accounts.create("Alice", "old", AccountType::Standard, b"salt").unwrap();
        assert!(change_own_password(&mut accounts, "Alice", "wrong", "new", b"s").unwrap_err().contains("not right"));
        assert!(accounts.verify("Alice", "old").is_some());
        change_own_password(&mut accounts, "Alice", "old", "new", b"s").unwrap();
        assert!(accounts.verify("Alice", "new").is_some() && accounts.verify("Alice", "old").is_none());
        // Its name in another case is the same account.
        change_own_password(&mut accounts, "alice", "new", "", b"s").unwrap();
        assert!(accounts.verify("Alice", "").is_some());
    }

    #[test]
    fn the_form_is_filled_by_keyboard_and_checks_the_new_password_twice() {
        let mut page = page();
        type_text(&mut page, "old");
        page.key(Key::Tab, Mods::default());
        type_text(&mut page, "new");
        page.key(Key::Tab, Mods::default());
        type_text(&mut page, "nex");
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Redraw);
        assert!(page.error.as_deref().unwrap().contains("do not match"));
        page.key(Key::Backspace, Mods::default());
        type_text(&mut page, "w");
        assert!(page.error.is_none(), "typing clears the complaint");
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::ChangePassword { old: "old".into(), new: "new".into() });
        // Refused: the reason shows, the fields stay.
        page.finish(Err("The current password is not right.".into()));
        assert_eq!(page.fields[0].text, "old");
        // Done: the fields empty, the change said.
        page.finish(Ok(()));
        assert!(page.fields.iter().all(|f| f.text.is_empty()) && page.focus == 0);
        assert!(page.done.is_some() && page.error.is_none());
        // Shift+Tab goes back round.
        page.key(Key::Tab, Mods { shift: true, ..Mods::default() });
        assert_eq!(page.focus, 2);
    }

    #[test]
    fn fields_and_the_button_are_clicked() {
        let mut page = page();
        let field = page.field_rect(1);
        assert_eq!(page.click(field.left + 3, field.top + 3), Outcome::Redraw);
        assert_eq!(page.focus, 1);
        let button = page.change_rect();
        assert_eq!(page.click(button.left + 3, button.top + 3), Outcome::ChangePassword { old: String::new(), new: String::new() });
        assert!(button.bottom + 30 < page.rect.bottom, "it fits the page");
        assert_eq!(page.click(page.rect.right - 2, page.rect.bottom - 2), Outcome::Nothing);
    }
}
