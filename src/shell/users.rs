//! The User Accounts window: the computer's accounts (name and type), with
//! Add user, Change password, Make administrator / Make standard user and
//! Delete. It opens only with an administrator's rights (the shell asks).
//!
//! The window edits nothing itself: each button gives an [`Action`] the
//! shell applies to the account store with [`apply`], which keeps the
//! store's own rules (a valid, unused name; the last administrator stays
//! one) and the window's (nobody deletes the account they are logged on
//! with). Layout and behaviour are plain functions of the panel's state;
//! drawing is the thin last part.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::{fit, paint_edit_box, Edit, Key, Mods, Shell, CAPTION, CAPTION_BUTTON, taskbar_height};
use crate::win32::gfx::Rect;
use crate::win32::security::accounts::{self, AccountType, Accounts};
use crate::win32::theme;
use crate::win32::user::Painter;

const WIDTH: i32 = 520;
const HEIGHT: i32 = 420;
const ROW: i32 = 26;
const BUTTON_H: i32 = 23;
const FIELD_H: i32 = 23;

/// An account as the window lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub admin: bool,
}

/// A change to the accounts, for the shell to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Create { name: String, password: String, admin: bool },
    SetPassword { name: String, password: String },
    SetType { name: String, admin: bool },
    Delete { name: String },
}

/// Make `action` on `accounts` (`current`: who is logged on; `salt` for a
/// new password). The error says why not, for the window to show.
pub fn apply(accounts: &mut Accounts, action: &Action, current: Option<&str>, salt: &[u8]) -> Result<(), String> {
    match action {
        Action::Create { name, password, admin } => {
            let kind = if *admin { AccountType::Administrator } else { AccountType::Standard };
            accounts.create(name, password, kind, salt).map(|_| ()).map_err(|e| e.to_string())
        }
        Action::SetPassword { name, password } => accounts.set_password(name, password, salt).map_err(|e| e.to_string()),
        Action::SetType { name, admin } => {
            let kind = if *admin { AccountType::Administrator } else { AccountType::Standard };
            accounts.set_type(name, kind).map_err(|e| e.to_string())
        }
        Action::Delete { name } => {
            if current.is_some_and(|c| c.eq_ignore_ascii_case(name)) {
                return Err("You cannot delete the account you are logged on with.".into());
            }
            accounts.delete(name).map(|_| ()).map_err(|e| e.to_string())
        }
    }
}

/// The form below the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Form {
    /// A new account: name, password, confirmation; an administrator?
    Add { fields: [Edit; 3], admin: bool, focus: usize },
    /// A new password for `name`, typed twice.
    Password { name: String, fields: [Edit; 2], focus: usize },
    /// Delete `name`? (Yes / No.)
    ConfirmDelete { name: String },
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Close,
    Caption,
    Row(usize),
    Add,
    Password,
    Type,
    Delete,
    Field(usize),
    AdminBox,
    Ok,
    Cancel,
}

/// What a click or key did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    /// Make this change (then `replace_accounts`, or `fail`).
    Act(Action),
    Close,
}

pub struct Panel {
    pub rect: Rect,
    pub rows: Vec<Row>,
    pub selected: Option<usize>,
    pub form: Option<Form>,
    pub error: Option<String>,
    /// Who is logged on (shown as "you").
    pub current: Option<String>,
    pub drag: Option<(i32, i32)>,
    /// Shown as a page of the Settings window (`embed`): no frame or
    /// caption of its own.
    pub embedded: bool,
}

pub fn rows(accounts: &Accounts) -> Vec<Row> {
    accounts.list().iter().map(|a| Row { name: a.name.clone(), admin: a.is_admin() }).collect()
}

impl Panel {
    pub fn new(rows: Vec<Row>, current: Option<String>, screen: (i32, i32)) -> Self {
        let (w, h) = (WIDTH.min(screen.0), HEIGHT.min(screen.1 - taskbar_height()));
        let x = ((screen.0 - w) / 2).max(0);
        let y = ((screen.1 - taskbar_height() - h) / 2).max(0);
        let selected = (!rows.is_empty()).then_some(0);
        Self { rect: Rect::sized(x, y, w, h), rows, selected, form: None, error: None, current, drag: None, embedded: false }
    }

    /// The accounts after a change: the form closes, the selection follows
    /// the account it was on (or `select`).
    pub fn replace_accounts(&mut self, rows: Vec<Row>, select: Option<&str>) {
        let keep = select.map(str::to_string).or_else(|| self.selected_row().map(|r| r.name.clone()));
        self.rows = rows;
        self.selected = keep.and_then(|name| self.rows.iter().position(|r| r.name.eq_ignore_ascii_case(&name))).or((!self.rows.is_empty()).then_some(0));
        self.form = None;
        self.error = None;
    }

    /// A change was refused: say why (the form stays to correct it).
    pub fn fail(&mut self, why: &str) {
        self.error = Some(why.into());
        if matches!(self.form, Some(Form::ConfirmDelete { .. })) {
            self.form = None;
        }
    }

    pub fn selected_row(&self) -> Option<&Row> {
        self.selected.and_then(|i| self.rows.get(i))
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn right(&self) -> i32 {
        self.rect.right - 18
    }

    fn top(&self) -> i32 {
        if self.embedded {
            self.rect.top + 14
        } else {
            self.rect.top + 3 + CAPTION + 14
        }
    }

    /// Show the panel as a page of the Settings window, filling `rect`.
    pub fn embed(&mut self, rect: Rect) {
        self.rect = rect;
        self.embedded = true;
    }

    pub fn caption_rect(&self) -> Rect {
        let r = self.rect;
        Rect::new(r.left + 3, r.top + 3, r.right - 3, r.top + 3 + CAPTION)
    }

    pub fn close_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 3 - CAPTION_BUTTON, self.rect.top + 3, CAPTION_BUTTON, CAPTION)
    }

    pub fn list_rect(&self) -> Rect {
        let top = self.top() + 40;
        Rect::new(self.left(), top, self.right(), top + 5 * ROW)
    }

    pub fn row_rect(&self, index: usize) -> Option<Rect> {
        let list = self.list_rect();
        let rect = Rect::sized(list.left, list.top + index as i32 * ROW, list.width(), ROW);
        (index < self.rows.len() && rect.bottom <= list.bottom).then_some(rect)
    }

    fn buttons_top(&self) -> i32 {
        self.list_rect().bottom + 10
    }

    fn button(&self, index: i32) -> Rect {
        let width = (self.right() - self.left() - 3 * 8) / 4;
        Rect::sized(self.left() + index * (width + 8), self.buttons_top(), width, BUTTON_H)
    }

    pub fn add_rect(&self) -> Rect {
        self.button(0)
    }

    pub fn password_rect(&self) -> Rect {
        self.button(1)
    }

    pub fn type_rect(&self) -> Rect {
        self.button(2)
    }

    pub fn delete_rect(&self) -> Rect {
        self.button(3)
    }

    fn form_top(&self) -> i32 {
        self.buttons_top() + BUTTON_H + 18
    }

    /// The form's text fields.
    pub fn field_rect(&self, index: usize) -> Rect {
        let x = self.left() + 130;
        Rect::new(x, self.form_top() + 20 + index as i32 * (FIELD_H + 6), self.right(), self.form_top() + 20 + index as i32 * (FIELD_H + 6) + FIELD_H)
    }

    pub fn admin_box_rect(&self) -> Rect {
        let below = self.field_rect(2);
        Rect::sized(self.left() + 130, below.bottom + 8, 16, 16)
    }

    pub fn ok_rect(&self) -> Rect {
        Rect::sized(self.right() - 2 * 84 + 4, self.rect.bottom - 14 - BUTTON_H, 80, BUTTON_H)
    }

    pub fn cancel_rect(&self) -> Rect {
        Rect::sized(self.right() - 80, self.rect.bottom - 14 - BUTTON_H, 80, BUTTON_H)
    }

    fn field_count(&self) -> usize {
        match &self.form {
            Some(Form::Add { .. }) => 3,
            Some(Form::Password { .. }) => 2,
            _ => 0,
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if !self.rect.contains(x, y) {
            return None;
        }
        if !self.embedded && self.close_rect().contains(x, y) {
            return Some(Hit::Close);
        }
        if !self.embedded && self.caption_rect().contains(x, y) {
            return Some(Hit::Caption);
        }
        if let Some(index) = (0..self.rows.len()).find(|&i| self.row_rect(i).is_some_and(|r| r.contains(x, y))) {
            return Some(Hit::Row(index));
        }
        for (rect, hit) in [(self.add_rect(), Hit::Add), (self.password_rect(), Hit::Password), (self.type_rect(), Hit::Type), (self.delete_rect(), Hit::Delete)] {
            if rect.contains(x, y) {
                return Some(hit);
            }
        }
        if self.form.is_some() {
            if let Some(index) = (0..self.field_count()).find(|&i| self.field_rect(i).contains(x, y)) {
                return Some(Hit::Field(index));
            }
            if matches!(self.form, Some(Form::Add { .. })) && self.admin_box_rect().inflate(2, 2).contains(x, y) {
                return Some(Hit::AdminBox);
            }
            if self.ok_rect().contains(x, y) {
                return Some(Hit::Ok);
            }
            if self.cancel_rect().contains(x, y) {
                return Some(Hit::Cancel);
            }
        }
        None
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    pub fn begin_add(&mut self) {
        self.form = Some(Form::Add { fields: [Edit::default(), Edit::secret(), Edit::secret()], admin: false, focus: 0 });
        self.error = None;
    }

    pub fn begin_password(&mut self) {
        if let Some(row) = self.selected_row() {
            self.form = Some(Form::Password { name: row.name.clone(), fields: [Edit::secret(), Edit::secret()], focus: 0 });
            self.error = None;
        }
    }

    /// Make the selected account the other type.
    pub fn switch_type(&mut self) -> Outcome {
        match self.selected_row() {
            Some(row) => Outcome::Act(Action::SetType { name: row.name.clone(), admin: !row.admin }),
            None => Outcome::Nothing,
        }
    }

    pub fn begin_delete(&mut self) {
        if let Some(row) = self.selected_row() {
            self.form = Some(Form::ConfirmDelete { name: row.name.clone() });
            self.error = None;
        }
    }

    /// OK in the form: check what was typed and make the change.
    pub fn submit(&mut self) -> Outcome {
        let action = match &self.form {
            None => return Outcome::Nothing,
            Some(Form::Add { fields, admin, .. }) => {
                let name = match accounts::validate_name(&fields[0].text) {
                    Ok(name) => name,
                    Err(error) => {
                        self.error = Some(error.to_string());
                        return Outcome::Redraw;
                    }
                };
                if fields[1].text != fields[2].text {
                    self.error = Some("The passwords do not match. Type them again.".into());
                    return Outcome::Redraw;
                }
                Action::Create { name, password: fields[1].text.clone(), admin: *admin }
            }
            Some(Form::Password { name, fields, .. }) => {
                if fields[0].text != fields[1].text {
                    self.error = Some("The passwords do not match. Type them again.".into());
                    return Outcome::Redraw;
                }
                Action::SetPassword { name: name.clone(), password: fields[0].text.clone() }
            }
            Some(Form::ConfirmDelete { name }) => Action::Delete { name: name.clone() },
        };
        Outcome::Act(action)
    }

    pub fn cancel(&mut self) {
        self.form = None;
        self.error = None;
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        let Some(hit) = self.hit(x, y) else {
            return Outcome::Nothing;
        };
        match hit {
            Hit::Close => Outcome::Close,
            Hit::Caption => {
                self.drag = Some((x - self.rect.left, y - self.rect.top));
                Outcome::Nothing
            }
            Hit::Row(index) => {
                self.selected = Some(index);
                Outcome::Redraw
            }
            Hit::Add => {
                self.begin_add();
                Outcome::Redraw
            }
            Hit::Password => {
                self.begin_password();
                Outcome::Redraw
            }
            Hit::Type => self.switch_type(),
            Hit::Delete => {
                self.begin_delete();
                Outcome::Redraw
            }
            Hit::Field(index) => {
                match &mut self.form {
                    Some(Form::Add { focus, .. }) | Some(Form::Password { focus, .. }) => *focus = index,
                    _ => {}
                }
                Outcome::Redraw
            }
            Hit::AdminBox => {
                if let Some(Form::Add { admin, .. }) = &mut self.form {
                    *admin = !*admin;
                }
                Outcome::Redraw
            }
            Hit::Ok => self.submit(),
            Hit::Cancel => {
                self.cancel();
                Outcome::Redraw
            }
        }
    }

    pub fn drag_to(&mut self, x: i32, y: i32, screen: (i32, i32)) -> bool {
        let Some((grab_x, grab_y)) = self.drag else {
            return false;
        };
        let (w, h) = (self.rect.width(), self.rect.height());
        let left = (x - grab_x).clamp(-w + 40, screen.0 - 40);
        let top = (y - grab_y).clamp(0, (screen.1 - taskbar_height() - CAPTION).max(0));
        self.rect = Rect::sized(left, top, w, h);
        true
    }

    /// The text box of the open form that has the keyboard, and where it
    /// is.
    pub fn text_box(&self) -> Option<(&Edit, Rect)> {
        let (fields, focus): (&[Edit], usize) = match self.form.as_ref()? {
            Form::Add { fields, focus, .. } => (fields, *focus),
            Form::Password { fields, focus, .. } => (fields, *focus),
            Form::ConfirmDelete { .. } => return None,
        };
        fields.get(focus).map(|edit| (edit, self.field_rect(focus)))
    }

    pub fn text_box_mut(&mut self) -> Option<&mut Edit> {
        match self.form.as_mut()? {
            Form::Add { fields, focus, .. } => fields.get_mut(*focus),
            Form::Password { fields, focus, .. } => fields.get_mut(*focus),
            Form::ConfirmDelete { .. } => None,
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        if let Some(form) = &mut self.form {
            match (key, form) {
                (Key::Escape, _) => {
                    self.cancel();
                    return Outcome::Redraw;
                }
                (Key::Enter, _) => return self.submit(),
                (Key::Char('y' | 'Y'), Form::ConfirmDelete { .. }) => return self.submit(),
                (Key::Char('n' | 'N'), Form::ConfirmDelete { .. }) => {
                    self.cancel();
                    return Outcome::Redraw;
                }
                (_, Form::ConfirmDelete { .. }) => return Outcome::Nothing,
                (Key::Tab, Form::Add { focus, .. }) => {
                    // The three fields, then the administrator box.
                    *focus = if mods.shift { (*focus + 3) % 4 } else { (*focus + 1) % 4 };
                    return Outcome::Redraw;
                }
                (Key::Char(' '), Form::Add { focus: 3, admin, .. }) => {
                    *admin = !*admin;
                    return Outcome::Redraw;
                }
                (Key::Tab, Form::Password { focus, .. }) => {
                    *focus = (*focus + 1) % 2;
                    return Outcome::Redraw;
                }
                (key, Form::Add { fields, focus, .. }) if *focus < 3 => {
                    let edited = fields[*focus].key(key, mods);
                    return if edited { Outcome::Redraw } else { Outcome::Nothing };
                }
                (key, Form::Password { fields, focus, .. }) => {
                    let edited = fields[*focus].key(key, mods);
                    return if edited { Outcome::Redraw } else { Outcome::Nothing };
                }
                _ => return Outcome::Nothing,
            }
        }
        let count = self.rows.len();
        match key {
            Key::Escape => Outcome::Close,
            Key::Up if count > 0 => {
                self.selected = Some(self.selected.map_or(count - 1, |s| s.saturating_sub(1)));
                Outcome::Redraw
            }
            Key::Down if count > 0 => {
                self.selected = Some(self.selected.map_or(0, |s| (s + 1).min(count - 1)));
                Outcome::Redraw
            }
            Key::Char('a' | 'A') if mods.alt => {
                self.begin_add();
                Outcome::Redraw
            }
            Key::Char('p' | 'P') if mods.alt => {
                self.begin_password();
                Outcome::Redraw
            }
            Key::Char('t' | 'T') if mods.alt => self.switch_type(),
            Key::Delete => {
                self.begin_delete();
                Outcome::Redraw
            }
            _ => Outcome::Nothing,
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        if self.embedded {
            p.fill(r, theme::surface());
        } else {
            Shell::paint_frame(p, r, self.caption_rect(), "User Accounts", Some(super::icons::Art::Page(super::icons::Page::Users)), true, &[(self.close_rect(), theme::GLYPH_CLOSE)]);
        }
        let (left, right, top) = (self.left(), self.right(), self.top());
        p.utext(left, top, "User Accounts", theme::text(), true);
        p.utext(left, top + 18, "Administrators can change the computer; standard users only their own things.", theme::text_dim(), false);
        let list = self.list_rect();
        theme::rounded_box(p, list.inflate(1, 1), 3, theme::well(), theme::border());
        for (index, row) in self.rows.iter().enumerate() {
            let Some(rect) = self.row_rect(index) else {
                break;
            };
            if self.selected == Some(index) {
                p.fill(rect, theme::selection());
            }
            let you = self.current.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(&row.name));
            let name = if you { format!("{} (you)", row.name) } else { row.name.clone() };
            p.utext(rect.left + 8, rect.top + (ROW - 13) / 2, &fit(&name, rect.width() - 140), theme::text(), false);
            let kind = String::from(if row.admin { "Administrator" } else { "Standard user" });
            p.utext(rect.right - 8 - glyphs::width(&kind), rect.top + (ROW - 13) / 2, &kind, theme::text_dim(), false);
        }
        let type_label = match self.selected_row() {
            Some(row) if row.admin => "Make standard",
            _ => "Make admin",
        };
        for (rect, label) in [(self.add_rect(), "Add user..."), (self.password_rect(), "Password..."), (self.type_rect(), type_label), (self.delete_rect(), "Delete")] {
            paint_button(p, rect, label, false);
        }
        let form_top = self.form_top();
        match &self.form {
            Some(Form::Add { fields, admin, focus }) => {
                p.utext(left, form_top, "Add a user", theme::text(), true);
                for (index, label) in ["User name", "Password", "Confirm password"].iter().enumerate() {
                    let rect = self.field_rect(index);
                    p.utext(left, rect.top + 5, label, theme::text_dim(), false);
                    paint_field(p, rect, &fields[index], *focus == index);
                }
                let check = self.admin_box_rect();
                theme::rounded_box(p, check, 3, if *admin { theme::accent_strong() } else { theme::well() }, if *focus == 3 { theme::accent() } else { theme::border() });
                if *admin {
                    p.utext(check.left + 3, check.top + 1, "x", 0xFFFFFF, true);
                }
                p.utext(check.right + 8, check.top + 1, "Administrator", theme::text(), false);
            }
            Some(Form::Password { name, fields, focus }) => {
                p.utext(left, form_top, &fit(&format!("New password for {name}"), right - left), theme::text(), true);
                for (index, label) in ["Password", "Confirm password"].iter().enumerate() {
                    let rect = self.field_rect(index);
                    p.utext(left, rect.top + 5, label, theme::text_dim(), false);
                    paint_field(p, rect, &fields[index], *focus == index);
                }
            }
            Some(Form::ConfirmDelete { name }) => {
                p.utext(left, form_top, &fit(&format!("Delete the account {name}?"), right - left), theme::text(), true);
                p.utext(left, form_top + 20, "Their files stay in C:\\Users. Press Y or OK to delete, N to keep it.", theme::text_dim(), false);
            }
            None => {}
        }
        if let Some(error) = &self.error {
            p.utext(left, self.ok_rect().top - 20, &fit(error, right - left), theme::error(), false);
        }
        if self.form.is_some() {
            paint_button(p, self.ok_rect(), "OK", true);
            paint_button(p, self.cancel_rect(), "Cancel", false);
        }
    }
}

fn paint_field(p: &mut Painter<'_>, rect: Rect, edit: &Edit, focused: bool) {
    if focused {
        paint_edit_box(p, rect, edit, false);
    } else {
        theme::rounded_box(p, rect, 3, theme::well(), theme::border());
        p.utext(rect.left + 5, rect.top + (rect.height() - 13) / 2, &edit.shown(), theme::text(), false);
    }
}

fn paint_button(p: &mut Painter<'_>, rect: Rect, label: &str, default: bool) {
    if default {
        theme::rounded(p, rect, 4, theme::accent_strong());
    } else {
        theme::rounded_box(p, rect, 4, theme::raised(), theme::border());
    }
    let text = String::from(label);
    p.utext(rect.left + (rect.width() - glyphs::width(&text)) / 2, rect.top + (rect.height() - 13) / 2, &text, if default { 0xFFFFFF } else { theme::text() }, false);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn accounts() -> Accounts {
        let mut accounts = Accounts::new([1, 2, 3]);
        accounts.create("Alice", "a", AccountType::Administrator, b"salt").unwrap();
        accounts
    }

    fn type_text(panel: &mut Panel, text: &str) {
        for ch in text.chars() {
            panel.key(Key::Char(ch), Mods::default());
        }
    }

    fn tab(panel: &mut Panel) {
        panel.key(Key::Tab, Mods::default());
    }

    fn alt(ch: char) -> Mods {
        let _ = ch;
        Mods { alt: true, ..Mods::default() }
    }

    #[test]
    fn actions_keep_the_account_rules() {
        let mut list = accounts();
        let add = Action::Create { name: "Bob".into(), password: "b".into(), admin: false };
        apply(&mut list, &add, Some("Alice"), b"s").unwrap();
        assert!(list.verify("Bob", "b").is_some_and(|a| !a.is_admin()));
        assert!(apply(&mut list, &add, Some("Alice"), b"s").unwrap_err().contains("already exists"));
        apply(&mut list, &Action::SetPassword { name: "Bob".into(), password: "new".into() }, Some("Alice"), b"s").unwrap();
        assert!(list.verify("Bob", "b").is_none() && list.verify("Bob", "new").is_some());
        // The last administrator stays one, and is not deleted.
        let demote = Action::SetType { name: "Alice".into(), admin: false };
        assert!(apply(&mut list, &demote, Some("Alice"), b"s").unwrap_err().contains("only administrator"));
        assert!(apply(&mut list, &Action::Delete { name: "Alice".into() }, Some("Bob"), b"s").unwrap_err().contains("only administrator"));
        // Nobody deletes the account they use.
        apply(&mut list, &Action::SetType { name: "Bob".into(), admin: true }, Some("Alice"), b"s").unwrap();
        assert!(apply(&mut list, &Action::Delete { name: "Alice".into() }, Some("Alice"), b"s").unwrap_err().contains("logged on"));
        apply(&mut list, &Action::Delete { name: "Alice".into() }, Some("Bob"), b"s").unwrap();
        assert_eq!(rows(&list), vec![Row { name: "Bob".into(), admin: true }]);
        assert!(apply(&mut list, &Action::Delete { name: "Nobody".into() }, None, b"s").is_err());
    }

    #[test]
    fn adding_a_user_by_keyboard() {
        let mut panel = Panel::new(rows(&accounts()), Some("Alice".into()), (1024, 768));
        assert_eq!(panel.key(Key::Char('a'), alt('a')), Outcome::Redraw);
        type_text(&mut panel, "Bob");
        tab(&mut panel);
        type_text(&mut panel, "pw");
        tab(&mut panel);
        type_text(&mut panel, "px");
        assert_eq!(panel.key(Key::Enter, Mods::default()), Outcome::Redraw);
        assert!(panel.error.as_deref().unwrap().contains("do not match"));
        panel.key(Key::Backspace, Mods::default());
        type_text(&mut panel, "w");
        // The administrator box: Tab to it, Space ticks it.
        tab(&mut panel);
        panel.key(Key::Char(' '), Mods::default());
        assert_eq!(panel.key(Key::Enter, Mods::default()), Outcome::Act(Action::Create { name: "Bob".into(), password: "pw".into(), admin: true }));
        // Refused: the form stays with the reason.
        panel.fail("An account with that name already exists.");
        assert!(panel.form.is_some() && panel.error.is_some());
        let mut list = accounts();
        list.create("Bob", "pw", AccountType::Administrator, b"s").unwrap();
        panel.replace_accounts(rows(&list), Some("Bob"));
        assert!(panel.form.is_none() && panel.error.is_none());
        assert_eq!(panel.selected_row().map(|r| r.name.as_str()), Some("Bob"));
    }

    #[test]
    fn bad_names_are_refused_before_the_store_sees_them() {
        let mut panel = Panel::new(rows(&accounts()), None, (1024, 768));
        panel.begin_add();
        type_text(&mut panel, "a/b");
        assert_eq!(panel.submit(), Outcome::Redraw);
        assert!(panel.error.is_some());
    }

    #[test]
    fn password_type_and_delete_work_on_the_selected_account() {
        let mut list = accounts();
        list.create("Bob", "b", AccountType::Standard, b"s").unwrap();
        let mut panel = Panel::new(rows(&list), Some("Alice".into()), (1024, 768));
        panel.key(Key::Down, Mods::default());
        assert_eq!(panel.selected_row().unwrap().name, "Bob");
        assert_eq!(panel.key(Key::Char('t'), alt('t')), Outcome::Act(Action::SetType { name: "Bob".into(), admin: true }));
        panel.key(Key::Char('p'), alt('p'));
        type_text(&mut panel, "new");
        tab(&mut panel);
        type_text(&mut panel, "new");
        assert_eq!(panel.key(Key::Enter, Mods::default()), Outcome::Act(Action::SetPassword { name: "Bob".into(), password: "new".into() }));
        panel.cancel();
        panel.key(Key::Delete, Mods::default());
        assert_eq!(panel.form, Some(Form::ConfirmDelete { name: "Bob".into() }));
        assert_eq!(panel.key(Key::Char('n'), Mods::default()), Outcome::Redraw);
        assert!(panel.form.is_none());
        panel.key(Key::Delete, Mods::default());
        assert_eq!(panel.key(Key::Char('y'), Mods::default()), Outcome::Act(Action::Delete { name: "Bob".into() }));
        // Refusing a delete closes its question and says why.
        panel.fail("You cannot delete the account you are logged on with.");
        assert!(panel.form.is_none() && panel.error.is_some());
        assert_eq!(panel.key(Key::Escape, Mods::default()), Outcome::Close);
    }

    #[test]
    fn buttons_and_rows_are_clicked() {
        let mut list = accounts();
        list.create("Bob", "b", AccountType::Standard, b"s").unwrap();
        let mut panel = Panel::new(rows(&list), None, (1024, 768));
        let row = panel.row_rect(1).unwrap();
        assert_eq!(panel.click(row.left + 4, row.top + 4), Outcome::Redraw);
        assert_eq!(panel.selected, Some(1));
        let t = panel.type_rect();
        assert_eq!(panel.click(t.left + 4, t.top + 4), Outcome::Act(Action::SetType { name: "Bob".into(), admin: true }));
        let add = panel.add_rect();
        panel.click(add.left + 4, add.top + 4);
        assert!(matches!(panel.form, Some(Form::Add { .. })));
        let field = panel.field_rect(2);
        panel.click(field.left + 4, field.top + 4);
        assert!(matches!(panel.form, Some(Form::Add { focus: 2, .. })));
        let check = panel.admin_box_rect();
        panel.click(check.left + 4, check.top + 4);
        assert!(matches!(panel.form, Some(Form::Add { admin: true, .. })));
        let cancel = panel.cancel_rect();
        panel.click(cancel.left + 4, cancel.top + 4);
        assert!(panel.form.is_none());
        let close = panel.close_rect();
        assert_eq!(panel.click(close.left + 4, close.top + 4), Outcome::Close);
        // Everything fits in the window.
        assert!(panel.cancel_rect().bottom <= panel.rect.bottom && panel.admin_box_rect().bottom < panel.ok_rect().top);
    }
}
