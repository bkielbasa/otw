//! The shell's text box that has the keyboard, wherever it is: a press
//! there places the caret (Shift: stretches the selection; a double click
//! takes the word), a drag selects (#629), a right-click, the menu key or
//! Shift+F10 opens its Cut / Copy / Paste menu (#628).
//!
//! Each kind of box is found here once (`text_box`, `text_box_mut`): the
//! log-on and elevation screens' fields, the launcher's and clipboard
//! history's search, the dialogs' (Run, Extract all, Save as), the
//! network panel's, the Settings pages' and a name being renamed. The
//! menu's commands go through the keys they stand for (Ctrl+X, Ctrl+C,
//! ...), so each owner reacts to a changed text as it does to typing
//! (the launcher searches again, Run's suggestions follow).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::panel::Scale;
use super::popup::{Anchor, Command, Item, Menu, Outcome, Style};

use super::edit::CaretPaint;
use super::{Button, DialogKind, DOUBLE_CLICK, Edit, EditCommand, Focus, Key, Look, MenuOwner, Mods, OpenMenu, Shell};
use crate::win32::caret;
use crate::win32::gfx::{Rect, Surface};

/// Where the text box that has the keyboard is (which of the shell's
/// parts owns it): its presses are taken where that part's are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TextAt {
    Elevation,
    Login,
    Launcher,
    Clip,
    Dialog,
    Panel,
    Settings,
    Rename,
}

/// The box: its owner, the rectangle a press is in it, where its text is,
/// the scale its menu is drawn at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TextBox {
    pub at: TextAt,
    pub rect: Rect,
    pub look: Look,
    pub scale: Scale,
}

/// The caret of the shell's text box that has the keyboard as the last
/// frame showed it (#647): it blinks at the user's GetCaretBlinkTime (on
/// for a period, off for one, from the last key or press), and a blink
/// puts back only its own pixels in the frame, not the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellCaret {
    pub(super) paint: CaretPaint,
    since: u64,
    blink: u32,
    next: Option<u64>,
}

impl ShellCaret {
    /// When it next blinks (`caret::now_us`'s clock); None: it does not.
    pub fn due(&self) -> Option<u64> {
        self.next
    }

    /// Where it is.
    pub fn rect(&self) -> Rect {
        self.paint.rect()
    }

    /// Whether it shows in `frame` now.
    pub fn on(&self) -> bool {
        self.paint.on
    }

    /// At `now`: on or off in `frame` as its blink has it then. The
    /// rectangle that changed, if any (only that need reach the screen).
    pub fn blink(&mut self, frame: &mut Surface, now: u64) -> Option<Rect> {
        if self.next.is_none_or(|due| now < due) {
            return None;
        }
        let (on, next) = caret::phase(self.since, now, self.blink);
        self.next = next;
        if on == self.paint.on {
            return None;
        }
        self.paint.draw(frame, on);
        Some(self.paint.rect())
    }
}

impl Shell {
    /// A key or a press: the text box's caret shows at once and its blink
    /// begins again, at the user's blink time (#647), as Windows' carets do.
    pub(super) fn caret_restart(&mut self) {
        self.caret_since = self.caret_now();
        self.caret_blink = caret::blink_ms(&self.user_key());
    }

    /// The caret's blink time: the user's as of the last key, unless a
    /// program set another for everyone since (SetCaretBlinkTime, #655).
    fn blink(&self) -> u32 {
        caret::session_blink().unwrap_or(self.caret_blink)
    }

    /// Now, for the caret's blink (`caret::now_us`'s clock).
    fn caret_now(&self) -> u64 {
        self.caret_clock.unwrap_or_else(caret::now_us)
    }

    /// Before a paint: the box that has the keyboard shows its caret or
    /// not, by its blink now.
    pub(super) fn caret_phase(&self) {
        if let Some((_, edit)) = self.text_box() {
            let (on, _) = caret::phase(self.caret_since, self.caret_now(), self.blink());
            edit.set_caret_off(!on);
        }
    }

    /// After a frame was painted whole (`frame`, the shell's layers
    /// included): the caret of the box that has the keyboard as it shows
    /// there, to blink without painting again. None when no box has the
    /// keyboard, or something was drawn over its caret (a menu, a panel):
    /// that stays as it is until the next frame.
    pub fn caret_frame(&self, frame: &Surface) -> Option<ShellCaret> {
        let (_, edit) = self.text_box()?;
        let paint = edit.take_caret_paint()?;
        if paint.area.is_empty() || !paint.shown_on(frame) {
            return None;
        }
        let (_, next) = caret::phase(self.caret_since, self.caret_now(), self.blink());
        Some(ShellCaret { paint, since: self.caret_since, blink: self.blink(), next })
    }

    /// The text box that has the keyboard, if one has.
    pub(super) fn text_box(&self) -> Option<(TextBox, &Edit)> {
        // A box of a window laid out at 100 % and drawn at `scale`: where it
        // is on the screen, its text at that scale (#1802).
        let boxed = |at: TextAt, rect: Rect, scale: Scale| TextBox { at, rect, look: Look::scaled(rect, scale), scale };
        if self.power.is_some() {
            return None;
        }
        if let Some(screen) = &self.elevation {
            let field = screen.layout(self.screen).field?;
            let b = TextBox { at: TextAt::Elevation, rect: field, look: screen.field_look(field), scale: screen.scale() };
            return Some((b, &screen.password));
        }
        if let Some(login) = &self.login {
            let rect = *login.layout(self.screen).fields.get(login.focus)?;
            let b = TextBox { at: TextAt::Login, rect, look: login.field_look(rect), scale: login.scale() };
            return Some((b, login.fields.get(login.focus)?));
        }
        if let Some(launcher) = &self.launcher.open {
            if launcher.question.is_some() || launcher.panel.is_some() {
                return None;
            }
            let b = TextBox { at: TextAt::Launcher, rect: launcher.search_rect(), look: launcher.search_look(), scale: launcher.scale };
            return Some((b, &launcher.edit));
        }
        if let Some(panel) = &self.cliphist.panel {
            if !panel.on || panel.asking || panel.menu.is_some() {
                return None;
            }
            let b = TextBox { at: TextAt::Clip, rect: panel.search_rect(), look: panel.search_look(), scale: panel.scale };
            return Some((b, &panel.edit));
        }
        if let Some(dialog) = &self.dialog {
            if !dialog.edit_focused {
                return None;
            }
            let edit = match &dialog.kind {
                DialogKind::Run(run) => &run.edit,
                DialogKind::Extract { edit, .. } | DialogKind::SaveAs { edit, .. } => edit,
                _ => return None,
            };
            return Some((boxed(TextAt::Dialog, dialog.on_screen(Self::dialog_edit_rect(dialog)), dialog.scale), edit));
        }
        if let Some(quick) = &self.quick {
            let (edit, rect, look) = quick.net_text_box()?;
            return Some((TextBox { at: TextAt::Panel, rect, look, scale: quick.scale }, edit));
        }
        if self.focus == Focus::Settings && !self.markup_focused() && !self.taskmgr_focus {
            if let Some(window) = &self.settings {
                if let Some((edit, rect)) = window.text_box() {
                    return Some((boxed(TextAt::Settings, window.on_screen(rect), window.scale), edit));
                }
            }
        }
        let rename = self.rename.as_ref()?;
        let (rect, scale) = (self.rename_rect(rename)?, self.rename_scale(rename));
        Some((TextBox { at: TextAt::Rename, rect, look: Look::scaled(rect, scale), scale }, &rename.edit))
    }

    /// The same box, to change.
    pub(super) fn text_box_mut(&mut self) -> Option<&mut Edit> {
        let at = self.text_box()?.0.at;
        match at {
            TextAt::Elevation => self.elevation.as_mut().map(|s| &mut s.password),
            TextAt::Login => self.login.as_mut().and_then(|l| l.fields.get_mut(l.focus)),
            TextAt::Launcher => self.launcher.open.as_mut().map(|l| &mut l.edit),
            TextAt::Clip => self.cliphist.panel.as_mut().map(|p| &mut p.edit),
            TextAt::Dialog => match self.dialog.as_mut().map(|d| &mut d.kind) {
                Some(DialogKind::Run(run)) => Some(&mut run.edit),
                Some(DialogKind::Extract { edit, .. } | DialogKind::SaveAs { edit, .. }) => Some(edit),
                _ => None,
            },
            TextAt::Panel => self.quick.as_mut().and_then(|q| q.net_text_box_mut()),
            TextAt::Settings => self.settings.as_mut().and_then(|w| w.text_box_mut()),
            TextAt::Rename => self.rename.as_mut().map(|r| &mut r.edit),
        }
    }

    /// A press where the part `at` takes presses: in its text box, the
    /// left button places the caret (and starts a drag), the right one
    /// opens the box's menu. Whether it was taken.
    pub(super) fn text_box_press(&mut self, x: i32, y: i32, button: Button, at: TextAt) -> bool {
        let Some((b, _)) = self.text_box().filter(|(b, _)| b.at == at && b.rect.contains(x, y)) else { return false };
        match button {
            Button::Left => {
                let double = self.text_double_click(x, y);
                let shift = self.mods.shift;
                if let Some(edit) = self.text_box_mut() {
                    edit.press(&b.look, x, shift, double);
                }
                self.text_drag = true;
                true
            }
            Button::Right => {
                self.open_field_menu(Some((x, y)));
                true
            }
        }
    }

    /// Whether a press is a double click: soon after the last one in a
    /// text box and near it (Windows' 4 by 4 pixels). A third is a first
    /// again.
    fn text_double_click(&mut self, x: i32, y: i32) -> bool {
        let now = crate::shell::now();
        let double = matches!(self.text_press, Some((px, py, at)) if (px - x).abs() <= 2 && (py - y).abs() <= 2 && now.duration_since(at) < DOUBLE_CLICK);
        self.text_press = if double { None } else { Some((x, y, now)) };
        double
    }

    /// After a press the shell's parts took: if it gave a text box the
    /// keyboard (a Settings field, the log-on form's), the caret goes
    /// where it was pressed, as in Windows.
    pub(super) fn text_box_follow(&mut self, x: i32, y: i32, before: Option<(TextAt, Rect)>) {
        let Some((b, _)) = self.text_box() else { return };
        if before == Some((b.at, b.rect)) || !b.rect.contains(x, y) {
            return;
        }
        self.text_press = Some((x, y, crate::shell::now()));
        if let Some(edit) = self.text_box_mut() {
            edit.press(&b.look, x, false, false);
        }
        self.text_drag = true;
    }

    /// Which box has the keyboard now, and where (to see whether a press
    /// changed it).
    pub(super) fn text_box_place(&self) -> Option<(TextAt, Rect)> {
        self.text_box().map(|(b, _)| (b.at, b.rect))
    }

    /// The pointer moved with the left button held in a text box: the
    /// selection follows. Whether it was such a drag.
    pub(super) fn text_box_drag(&mut self, x: i32) -> bool {
        if !self.text_drag {
            return false;
        }
        let Some((b, _)) = self.text_box() else {
            self.text_drag = false;
            return false;
        };
        if let Some(edit) = self.text_box_mut() {
            edit.drag(&b.look, x);
        }
        self.caret_restart();
        true
    }

    /// The button let go: a drag in a text box ends. Whether there was one.
    pub(super) fn text_box_release(&mut self) -> bool {
        if !std::mem::take(&mut self.text_drag) {
            return false;
        }
        if let Some(edit) = self.text_box_mut() {
            edit.release();
        }
        true
    }

    // ── The menu ─────────────────────────────────────────────────────────

    /// The text box's menu, as Windows' edit controls have it (Undo, Cut,
    /// Copy, Paste, Delete, Select All), what can't be done now greyed;
    /// at `at`, else (from the keyboard) under the caret. Drawn at the
    /// box's scale.
    pub(super) fn open_field_menu(&mut self, at: Option<(i32, i32)>) {
        let Some((b, edit)) = self.text_box() else { return };
        let items = Self::field_items_of(edit);
        let (x, y) = at.unwrap_or_else(|| (edit.caret_x(&b.look).clamp(b.rect.left, b.rect.right), b.rect.bottom));
        let mut menu = Menu::open_scaled(items, Style::Plain, Anchor::Point(x, y), self.screen, b.scale);
        if at.is_none() {
            menu.key(Key::Down);
        }
        self.menu = Some(OpenMenu { menu, owner: MenuOwner::Field });
    }

    fn field_items_of(edit: &Edit) -> Vec<Item> {
        let item = |label: &str, accel: &str, command: EditCommand| Item::command(label, Command::Field(command)).accel(accel).enabled(edit.can(command));
        vec![
            item("&Undo", "Ctrl+Z", EditCommand::Undo),
            Item::separator(),
            item("Cu&t", "Ctrl+X", EditCommand::Cut),
            item("&Copy", "Ctrl+C", EditCommand::Copy),
            item("&Paste", "Ctrl+V", EditCommand::Paste),
            item("&Delete", "Del", EditCommand::Delete),
            Item::separator(),
            item("Select &All", "Ctrl+A", EditCommand::SelectAll),
        ]
    }

    /// The menu's items for the text box that has the keyboard (tests).
    pub(super) fn field_items(&self) -> Vec<Item> {
        self.text_box().map(|(_, edit)| Self::field_items_of(edit)).unwrap_or_default()
    }

    /// A command of a text box's menu, done as its key: the box's owner
    /// takes it as it takes typing.
    pub(super) fn field_command(&mut self, command: EditCommand) {
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        let (key, mods) = match command {
            EditCommand::Undo => (Key::Char('z'), ctrl),
            EditCommand::Cut => (Key::Char('x'), ctrl),
            EditCommand::Copy => (Key::Char('c'), ctrl),
            EditCommand::Paste => (Key::Char('v'), ctrl),
            EditCommand::Delete => (Key::Delete, Mods::default()),
            EditCommand::SelectAll => (Key::Char('a'), ctrl),
        };
        self.key(key, mods);
    }

    /// A key while the text box's menu is open, or one that opens it (the
    /// menu key, Shift+F10). Whether it was taken.
    pub(super) fn field_menu_key(&mut self, key: Key, mods: Mods) -> bool {
        if let Some(open) = self.menu.as_mut().filter(|m| m.owner == MenuOwner::Field) {
            let outcome = if key == Key::Apps || key == Key::F10 || (mods.alt && !matches!(key, Key::Char(_))) { Outcome::Dismiss } else { open.menu.key(key) };
            self.field_menu_outcome(outcome);
            return true;
        }
        // (Clipboard history's menu key is its item's menu.)
        let opens = key == Key::Apps || (key == Key::F10 && mods.shift && !mods.ctrl && !mods.alt);
        if opens && self.menu.is_none() && self.text_box().is_some_and(|(b, _)| b.at != TextAt::Clip) {
            self.open_field_menu(None);
            return true;
        }
        false
    }

    fn field_menu_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Chosen(Command::Field(command)) => {
                self.menu = None;
                self.field_command(command);
            }
            Outcome::Dismiss | Outcome::Chosen(_) => self.menu = None,
            Outcome::None | Outcome::Changed | Outcome::Next | Outcome::Previous => {}
        }
    }

    /// A press with the text box's menu open: on it, an item; elsewhere
    /// the menu closes (and the press goes on). Whether it was taken.
    pub(super) fn field_menu_press(&mut self, x: i32, y: i32, button: Button) -> bool {
        let Some(open) = self.menu.as_mut().filter(|m| m.owner == MenuOwner::Field) else { return false };
        if open.menu.contains(x, y) {
            if button == Button::Left {
                let outcome = open.menu.click(x, y);
                self.field_menu_outcome(outcome);
            }
            return true;
        }
        self.menu = None;
        false
    }

    /// The pointer over the text box's menu: its item lights up.
    pub(super) fn field_menu_hover(&mut self, x: i32, y: i32) -> Option<bool> {
        let open = self.menu.as_mut().filter(|m| m.owner == MenuOwner::Field)?;
        Some(open.menu.hover(x, y) != Outcome::None)
    }

    /// What a screen reader says of the text box that has the keyboard:
    /// its text (a password's length) and what is selected in it.
    pub fn text_box_spoken(&self) -> Option<String> {
        let (_, edit) = self.text_box()?;
        Some(format!("Edit, {}", edit.spoken()))
    }

    /// What a screen reader says with the text box's menu open: the item
    /// lit, whether it can be done, its key.
    pub(super) fn field_menu_spoken(&self) -> Option<String> {
        let open = self.menu.as_ref().filter(|m| m.owner == MenuOwner::Field)?;
        let label = open.menu.hot_label()?.replace('&', "");
        let item = self.field_items().into_iter().find(|i| i.label.replace('&', "") == label)?;
        let state = if item.enabled { "" } else { ", unavailable" };
        Some(format!("{label}{state}, {}, menu item", item.accel))
    }
}
