//! The Firewall settings window: the firewall on or off, blocking every
//! incoming connection, asking about new programs, and the rules (each
//! with its program, direction and action, to switch off or delete), with
//! "Allow an app" and "Block an app" to add one for a program.
//!
//! It edits a [`Policy`] in memory; the shell saves it (through the
//! firewall's store) after each change. Layout and behaviour are here, as
//! plain functions of the panel's state; drawing is the thin last part.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::volume::{parse_path, Volume};
use super::{fit, paint_edit_box, with_clip, Edit, Key, Mods, Shell, CAPTION, CAPTION_BUTTON, taskbar_height};
use crate::win32::firewall::{program_name, Action, Direction, Policy, Rule};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

const WIDTH: i32 = 600;
const HEIGHT: i32 = 470;
const ROW: i32 = 24;
const SWITCH_W: i32 = 36;
const SWITCH_H: i32 = 18;
const BUTTON_H: i32 = 23;

/// The settings the panel switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Enabled,
    BlockAllInbound,
    Notify,
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Close,
    Caption,
    Switch(Setting),
    Row(usize),
    Toggle(usize),
    Delete(usize),
    AllowApp,
    BlockApp,
    Add,
    Cancel,
    Edit,
}

/// What a click or key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    /// The view changed (selection, typing).
    Redraw,
    /// The policy changed: save it.
    Changed,
    Close,
}

/// A program path being typed, for an Allow or Block rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adding {
    pub action: Action,
    pub edit: Edit,
}

pub struct Panel {
    pub rect: Rect,
    pub policy: Policy,
    pub selected: Option<usize>,
    pub scroll: usize,
    pub adding: Option<Adding>,
    /// Why the last "Add" did nothing.
    pub error: Option<String>,
    /// The caption is being dragged, grabbed at this offset.
    pub drag: Option<(i32, i32)>,
    /// Shown as a page of the Settings window (`embed`): no frame or
    /// caption of its own.
    pub embedded: bool,
}

impl Panel {
    pub fn new(policy: Policy, screen: (i32, i32)) -> Self {
        let (w, h) = (WIDTH.min(screen.0), HEIGHT.min(screen.1 - taskbar_height()));
        let x = ((screen.0 - w) / 2).max(0);
        let y = ((screen.1 - taskbar_height() - h) / 2).max(0);
        Self { rect: Rect::sized(x, y, w, h), policy, selected: None, scroll: 0, adding: None, error: None, drag: None, embedded: false }
    }

    /// Take a policy changed elsewhere (a prompt's answer), keeping the
    /// selected rule selected.
    pub fn replace_policy(&mut self, policy: Policy) {
        let selected = self.selected.and_then(|i| self.policy.rules.get(i)).map(|r| r.id.clone());
        self.policy = policy;
        self.selected = selected.and_then(|id| self.policy.rules.iter().position(|r| r.id == id));
        self.scroll = self.scroll.min(self.policy.rules.len().saturating_sub(1));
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

    fn setting_row(setting: Setting) -> i32 {
        match setting {
            Setting::Enabled => 0,
            Setting::BlockAllInbound => 1,
            Setting::Notify => 2,
        }
    }

    pub fn switch_rect(&self, setting: Setting) -> Rect {
        let y = self.top() + 44 + Self::setting_row(setting) * 28;
        Rect::sized(self.right() - SWITCH_W, y, SWITCH_W, SWITCH_H)
    }

    /// The rules' list, below its heading and column titles.
    pub fn list_rect(&self) -> Rect {
        let top = self.top() + 44 + 3 * 28 + 44;
        Rect::new(self.left(), top, self.right(), self.bottom_bar_top() - 22)
    }

    fn bottom_bar_top(&self) -> i32 {
        self.rect.bottom - 14 - BUTTON_H
    }

    pub fn visible_rows(&self) -> usize {
        (self.list_rect().height() / ROW).max(1) as usize
    }

    /// The row of rule `index`, when it is scrolled into view.
    pub fn row_rect(&self, index: usize) -> Option<Rect> {
        let row = index.checked_sub(self.scroll)?;
        if row >= self.visible_rows() || index >= self.policy.rules.len() {
            return None;
        }
        let list = self.list_rect();
        Some(Rect::sized(list.left, list.top + row as i32 * ROW, list.width(), ROW))
    }

    fn columns(&self) -> [i32; 4] {
        let right = self.right();
        // Program, Direction, Action, On (the delete button at the end).
        [self.left() + 8, right - 250, right - 170, right - 96]
    }

    pub fn toggle_rect(&self, index: usize) -> Option<Rect> {
        let row = self.row_rect(index)?;
        let x = self.columns()[3];
        Some(Rect::sized(x, row.top + (ROW - 16) / 2, 32, 16))
    }

    pub fn delete_rect(&self, index: usize) -> Option<Rect> {
        let row = self.row_rect(index)?;
        Some(Rect::sized(row.right - 56, row.top + 3, 52, ROW - 6))
    }

    fn button(&self, index: i32, width: i32) -> Rect {
        Rect::sized(self.left() + index * (width + 8), self.bottom_bar_top(), width, BUTTON_H)
    }

    pub fn allow_app_rect(&self) -> Rect {
        self.button(0, 120)
    }

    pub fn block_app_rect(&self) -> Rect {
        self.button(1, 120)
    }

    /// The text box that has the keyboard, and where it is: a program
    /// being added.
    pub fn text_box(&self) -> Option<(&Edit, Rect)> {
        self.adding.as_ref().map(|a| (&a.edit, self.edit_rect()))
    }

    pub fn text_box_mut(&mut self) -> Option<&mut Edit> {
        self.adding.as_mut().map(|a| &mut a.edit)
    }

    pub fn edit_rect(&self) -> Rect {
        let top = self.bottom_bar_top();
        Rect::new(self.left() + 118, top + 1, self.right() - 2 * 80 - 8, top + BUTTON_H - 1)
    }

    pub fn add_rect(&self) -> Rect {
        Rect::sized(self.right() - 2 * 80 + 4, self.bottom_bar_top(), 74, BUTTON_H)
    }

    pub fn cancel_rect(&self) -> Rect {
        Rect::sized(self.right() - 74, self.bottom_bar_top(), 74, BUTTON_H)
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
        for setting in [Setting::Enabled, Setting::BlockAllInbound, Setting::Notify] {
            // The whole line switches, as in Windows' settings.
            let switch = self.switch_rect(setting);
            if Rect::new(self.left(), switch.top - 4, switch.right, switch.bottom + 4).contains(x, y) {
                return Some(Hit::Switch(setting));
            }
        }
        for index in self.scroll..self.policy.rules.len() {
            let Some(row) = self.row_rect(index) else {
                break;
            };
            if !row.contains(x, y) {
                continue;
            }
            if self.toggle_rect(index).is_some_and(|r| r.inflate(4, 4).contains(x, y)) {
                return Some(Hit::Toggle(index));
            }
            if self.delete_rect(index).is_some_and(|r| r.contains(x, y)) {
                return Some(Hit::Delete(index));
            }
            return Some(Hit::Row(index));
        }
        if self.adding.is_some() {
            for (rect, hit) in [(self.edit_rect(), Hit::Edit), (self.add_rect(), Hit::Add), (self.cancel_rect(), Hit::Cancel)] {
                if rect.contains(x, y) {
                    return Some(hit);
                }
            }
        } else {
            for (rect, hit) in [(self.allow_app_rect(), Hit::AllowApp), (self.block_app_rect(), Hit::BlockApp)] {
                if rect.contains(x, y) {
                    return Some(hit);
                }
            }
        }
        None
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    pub fn setting(&self, setting: Setting) -> bool {
        let s = &self.policy.settings;
        match setting {
            Setting::Enabled => s.enabled,
            Setting::BlockAllInbound => s.block_all_inbound,
            Setting::Notify => s.notify,
        }
    }

    pub fn switch(&mut self, setting: Setting) {
        let s = &mut self.policy.settings;
        match setting {
            Setting::Enabled => s.enabled = !s.enabled,
            Setting::BlockAllInbound => s.block_all_inbound = !s.block_all_inbound,
            Setting::Notify => s.notify = !s.notify,
        }
    }

    pub fn toggle(&mut self, index: usize) -> bool {
        match self.policy.rules.get_mut(index) {
            Some(rule) => {
                rule.enabled = !rule.enabled;
                true
            }
            None => false,
        }
    }

    pub fn delete(&mut self, index: usize) -> bool {
        if index >= self.policy.rules.len() {
            return false;
        }
        self.policy.rules.remove(index);
        self.selected = match self.selected {
            Some(selected) if selected == index => None,
            Some(selected) if selected > index => Some(selected - 1),
            other => other,
        };
        self.scroll = self.scroll.min(self.policy.rules.len().saturating_sub(1));
        true
    }

    /// Start typing the program for an Allow or Block rule.
    pub fn begin_adding(&mut self, action: Action) {
        self.adding = Some(Adding { action, edit: Edit::new("C:\\", false) });
        self.error = None;
    }

    /// Add rules for the program typed: Allow lets other computers reach
    /// it; Block stops it both ways. On `volume`, the program must exist.
    pub fn add(&mut self, volume: Option<&Volume>) -> bool {
        let Some(adding) = &self.adding else {
            return false;
        };
        let path = adding.edit.text.trim().trim_matches('"').to_string();
        let action = adding.action;
        let file = program_name(&path);
        if path.is_empty() || file.is_empty() || path.ends_with(['\\', '/', ':']) {
            self.error = Some("Type the full path of the program, such as C:\\Program Files\\App\\app.exe.".into());
            return false;
        }
        if let Some(volume) = volume {
            if !volume.exists(&parse_path(&path)) {
                self.error = Some(format!("Cannot find the program '{path}'."));
                return false;
            }
        }
        let directions: &[Direction] = match action {
            Action::Allow => &[Direction::In],
            Action::Block => &[Direction::In, Direction::Out],
        };
        let name = file.to_string();
        for &direction in directions {
            let id = self.policy.new_id();
            self.policy.rules.push(Rule::for_program(&id, &name, &path, direction, action));
        }
        self.adding = None;
        self.error = None;
        self.selected = Some(self.policy.rules.len() - 1);
        self.ensure_visible();
        true
    }

    fn ensure_visible(&mut self) {
        if let Some(selected) = self.selected {
            let visible = self.visible_rows();
            if selected < self.scroll {
                self.scroll = selected;
            } else if selected >= self.scroll + visible {
                self.scroll = selected + 1 - visible;
            }
        }
    }

    pub fn wheel(&mut self, lines: i32) {
        let max = self.policy.rules.len().saturating_sub(self.visible_rows()) as i32;
        self.scroll = (self.scroll as i32 - lines * 3).clamp(0, max.max(0)) as usize;
    }

    /// A left click at (x, y).
    pub fn click(&mut self, x: i32, y: i32, volume: Option<&Volume>) -> Outcome {
        let Some(hit) = self.hit(x, y) else {
            return Outcome::Nothing;
        };
        match hit {
            Hit::Close => Outcome::Close,
            Hit::Caption => {
                self.drag = Some((x - self.rect.left, y - self.rect.top));
                Outcome::Nothing
            }
            Hit::Switch(setting) => {
                self.switch(setting);
                Outcome::Changed
            }
            Hit::Row(index) => {
                self.selected = Some(index);
                Outcome::Redraw
            }
            Hit::Toggle(index) => {
                self.selected = Some(index);
                if self.toggle(index) {
                    Outcome::Changed
                } else {
                    Outcome::Nothing
                }
            }
            Hit::Delete(index) => {
                if self.delete(index) {
                    Outcome::Changed
                } else {
                    Outcome::Nothing
                }
            }
            Hit::AllowApp => {
                self.begin_adding(Action::Allow);
                Outcome::Redraw
            }
            Hit::BlockApp => {
                self.begin_adding(Action::Block);
                Outcome::Redraw
            }
            Hit::Add => {
                if self.add(volume) {
                    Outcome::Changed
                } else {
                    Outcome::Redraw
                }
            }
            Hit::Cancel => {
                self.adding = None;
                self.error = None;
                Outcome::Redraw
            }
            Hit::Edit => Outcome::Nothing,
        }
    }

    /// Move the panel (its caption dragged) on a screen of `screen`.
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

    pub fn key(&mut self, key: Key, mods: Mods, volume: Option<&Volume>) -> Outcome {
        if let Some(adding) = &mut self.adding {
            return match key {
                Key::Enter => {
                    if self.add(volume) {
                        Outcome::Changed
                    } else {
                        Outcome::Redraw
                    }
                }
                Key::Escape => {
                    self.adding = None;
                    self.error = None;
                    Outcome::Redraw
                }
                key => {
                    if adding.edit.key(key, mods) {
                        Outcome::Redraw
                    } else {
                        Outcome::Nothing
                    }
                }
            };
        }
        let count = self.policy.rules.len();
        match key {
            Key::Escape => Outcome::Close,
            Key::Up if count > 0 => {
                self.selected = Some(self.selected.map_or(count - 1, |s| s.saturating_sub(1)));
                self.ensure_visible();
                Outcome::Redraw
            }
            Key::Down if count > 0 => {
                self.selected = Some(self.selected.map_or(0, |s| (s + 1).min(count - 1)));
                self.ensure_visible();
                Outcome::Redraw
            }
            Key::Char(' ') | Key::Delete => {
                let Some(index) = self.selected else {
                    return Outcome::Nothing;
                };
                let done = if key == Key::Delete { self.delete(index) } else { self.toggle(index) };
                if done {
                    Outcome::Changed
                } else {
                    Outcome::Nothing
                }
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
            Shell::paint_frame(p, r, self.caption_rect(), "Firewall", Some(super::icons::Art::Page(super::icons::Page::Firewall)), true, &[(self.close_rect(), theme::GLYPH_CLOSE)]);
        }
        let (left, right, top) = (self.left(), self.right(), self.top());
        let settings = self.policy.settings;
        p.utext(left, top, "OTW Firewall", theme::text(), true);
        let status = if !settings.enabled {
            "Off: programs on other computers can reach every program here."
        } else if settings.block_all_inbound {
            "On: every incoming connection is blocked, allowed programs' too."
        } else {
            "On: other computers reach only the programs you allow."
        };
        p.utext(left, top + 18, status, if settings.enabled { theme::text_dim() } else { theme::close_pressed() }, false);
        for (setting, label) in [
            (Setting::Enabled, "Firewall"),
            (Setting::BlockAllInbound, "Block all incoming connections"),
            (Setting::Notify, "Ask me when a program first accepts connections"),
        ] {
            let switch = self.switch_rect(setting);
            let enabled = setting == Setting::Enabled || settings.enabled;
            p.utext(left, switch.top + 2, label, if enabled { theme::text() } else { theme::text_disabled() }, false);
            paint_switch(p, switch, self.setting(setting), enabled);
        }
        let list = self.list_rect();
        p.utext(left, list.top - 38, "Rules", theme::text(), true);
        let columns = self.columns();
        for (x, title) in columns.iter().zip(["Program", "Direction", "Action", "On"]) {
            p.utext(*x, list.top - 18, title, theme::text_dim(), false);
        }
        theme::rounded_box(p, list.inflate(1, 1), 3, theme::well(), theme::border());
        if self.policy.rules.is_empty() {
            p.utext(left + 8, list.top + 6, "No rules yet. Programs are asked about when they first accept connections.", theme::text_dim(), false);
        }
        with_clip(p, list, |p| {
            for index in self.scroll..self.policy.rules.len() {
                let Some(row) = self.row_rect(index) else {
                    break;
                };
                self.paint_row(p, index, row, columns);
            }
        });
        if let Some(error) = &self.error {
            p.utext(left, self.bottom_bar_top() - 17, &fit(error, right - left), theme::error(), false);
        }
        match &self.adding {
            Some(adding) => {
                let label = match adding.action {
                    Action::Allow => "Program to allow:",
                    Action::Block => "Program to block:",
                };
                p.utext(left, self.bottom_bar_top() + 5, label, theme::text(), false);
                paint_edit_box(p, self.edit_rect(), &adding.edit, false);
                paint_button(p, self.add_rect(), "Add", true);
                paint_button(p, self.cancel_rect(), "Cancel", false);
            }
            None => {
                paint_button(p, self.allow_app_rect(), "Allow an app...", false);
                paint_button(p, self.block_app_rect(), "Block an app...", false);
            }
        }
    }

    fn paint_row(&self, p: &mut Painter<'_>, index: usize, row: Rect, columns: [i32; 4]) {
        let rule = &self.policy.rules[index];
        if self.selected == Some(index) {
            p.fill(row, theme::selection());
        }
        let y = row.top + (ROW - 13) / 2;
        let color = if rule.enabled { theme::text() } else { theme::text_disabled() };
        let program = match &rule.program {
            Some(path) => format!("{}  {path}", program_name(path)),
            None if rule.name.is_empty() => "Any program".into(),
            None => format!("Any program  ({})", rule.name),
        };
        p.utext(columns[0], y, &fit(&program, columns[1] - columns[0] - 10), color, false);
        let direction: &str = match rule.direction {
            Direction::In => "Incoming",
            Direction::Out => "Outgoing",
        };
        p.utext(columns[1], y, direction, color, false);
        let (action, action_color): (&str, _) = match rule.action {
            Action::Allow => ("Allow", if rule.enabled { theme::success() } else { theme::text_disabled() }),
            Action::Block => ("Block", if rule.enabled { theme::error() } else { theme::text_disabled() }),
        };
        p.utext(columns[2], y, action, action_color, false);
        if let Some(toggle) = self.toggle_rect(index) {
            paint_switch(p, toggle, rule.enabled, true);
        }
        if let Some(delete) = self.delete_rect(index) {
            paint_button(p, delete, "Delete", false);
        }
    }
}

/// An on/off switch: a pill, accent when on, with its knob at that end.
fn paint_switch(p: &mut Painter<'_>, rect: Rect, on: bool, enabled: bool) {
    let radius = rect.height() / 2;
    let fill = match (on, enabled) {
        (true, true) => theme::accent_strong(),
        (true, false) => theme::border(),
        (false, _) => theme::raised(),
    };
    theme::rounded_box(p, rect, radius, fill, if on { fill } else { theme::border() });
    let knob = rect.height() - 6;
    let x = if on { rect.right - 3 - knob } else { rect.left + 3 };
    let color = match (enabled, on) {
        (false, _) => theme::text_disabled(),
        (true, true) => theme::on_accent(),
        (true, false) => theme::text(),
    };
    theme::rounded(p, Rect::sized(x, rect.top + 3, knob, knob), knob / 2, color);
}

fn paint_button(p: &mut Painter<'_>, rect: Rect, label: &str, default: bool) {
    if default {
        theme::rounded(p, rect, 4, theme::accent_strong());
    } else {
        theme::rounded_box(p, rect, 4, theme::raised(), theme::border());
    }
    let text = String::from(label);
    let width = glyphs::width(&text);
    p.utext(rect.left + (rect.width() - width) / 2, rect.top + (rect.height() - 13) / 2, &text, if default { 0xFFFFFF } else { theme::text() }, false);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::firewall::Settings;

    fn center(rect: Rect) -> (i32, i32) {
        (rect.left + rect.width() / 2, rect.top + rect.height() / 2)
    }

    fn panel_with(rules: usize) -> Panel {
        let rules = (0..rules)
            .map(|i| Rule::for_program(&format!("{{R{i}}}"), "app", &format!("C:\\APP{i}.EXE"), Direction::In, Action::Allow))
            .collect();
        Panel::new(Policy { settings: Settings::default(), rules }, (1024, 768))
    }

    #[test]
    fn the_panel_is_centred_and_fits_small_screens() {
        let panel = panel_with(0);
        assert_eq!(panel.rect.width(), WIDTH);
        assert_eq!(panel.rect.left, (1024 - WIDTH) / 2);
        let small = Panel::new(Policy::default(), (640, 480));
        assert!(small.rect.bottom <= 480 - taskbar_height());
        assert!(small.visible_rows() >= 1);
    }

    #[test]
    fn switches_turn_settings_on_and_off() {
        let mut panel = panel_with(0);
        assert!(panel.setting(Setting::Enabled));
        let (x, y) = center(panel.switch_rect(Setting::Enabled));
        assert_eq!(panel.click(x, y, None), Outcome::Changed);
        assert!(!panel.policy.settings.enabled);
        // The label switches too.
        let label = panel.switch_rect(Setting::BlockAllInbound);
        assert_eq!(panel.click(panel.left() + 5, label.top + 5, None), Outcome::Changed);
        assert!(panel.policy.settings.block_all_inbound);
        let (x, y) = center(panel.switch_rect(Setting::Notify));
        panel.click(x, y, None);
        assert!(!panel.policy.settings.notify);
    }

    #[test]
    fn rules_toggle_and_delete_by_mouse_and_keyboard() {
        let mut panel = panel_with(3);
        let (x, y) = center(panel.toggle_rect(1).unwrap());
        assert_eq!(panel.click(x, y, None), Outcome::Changed);
        assert!(!panel.policy.rules[1].enabled);
        assert_eq!(panel.key(Key::Char(' '), Mods::default(), None), Outcome::Changed);
        assert!(panel.policy.rules[1].enabled);
        let (x, y) = center(panel.delete_rect(0).unwrap());
        assert_eq!(panel.click(x, y, None), Outcome::Changed);
        assert_eq!(panel.policy.rules.len(), 2);
        assert_eq!(panel.selected, Some(0), "the selection follows its rule");
        assert_eq!(panel.policy.rules[0].id, "{R1}");
        assert_eq!(panel.key(Key::Down, Mods::default(), None), Outcome::Redraw);
        assert_eq!(panel.key(Key::Delete, Mods::default(), None), Outcome::Changed);
        assert_eq!(panel.policy.rules.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["{R1}"]);
        let (x, y) = center(panel.row_rect(0).unwrap());
        assert_eq!(panel.click(x, y, None), Outcome::Redraw);
        assert_eq!(panel.selected, Some(0));
        assert_eq!(panel.key(Key::Escape, Mods::default(), None), Outcome::Close);
    }

    #[test]
    fn allow_an_app_adds_an_inbound_rule_for_the_typed_path() {
        let mut panel = panel_with(0);
        let (x, y) = center(panel.allow_app_rect());
        assert_eq!(panel.click(x, y, None), Outcome::Redraw);
        let adding = panel.adding.as_mut().unwrap();
        assert_eq!(adding.action, Action::Allow);
        for ch in "Games\\Server.exe".chars() {
            adding.edit.key(Key::Char(ch), Mods::default());
        }
        assert_eq!(panel.key(Key::Enter, Mods::default(), None), Outcome::Changed);
        assert!(panel.adding.is_none());
        let rule = &panel.policy.rules[0];
        assert_eq!((rule.direction, rule.action, rule.program.as_deref(), rule.name.as_str()), (Direction::In, Action::Allow, Some("C:\\Games\\Server.exe"), "Server.exe"));
    }

    #[test]
    fn block_an_app_blocks_it_both_ways_and_ids_stay_unique() {
        let mut panel = panel_with(1);
        panel.begin_adding(Action::Block);
        panel.adding.as_mut().unwrap().edit = Edit::new("C:\\BAD.EXE", false);
        let (x, y) = center(panel.add_rect());
        assert_eq!(panel.click(x, y, None), Outcome::Changed);
        let added: Vec<_> = panel.policy.rules[1..].iter().map(|r| (r.direction, r.action)).collect();
        assert_eq!(added, [(Direction::In, Action::Block), (Direction::Out, Action::Block)]);
        let mut ids: Vec<_> = panel.policy.rules.iter().map(|r| r.id.clone()).collect();
        ids.dedup();
        assert_eq!(ids.len(), 3);
    }

    #[test]
    fn adding_needs_a_program_that_exists() {
        let root = crate::win32::crt::TestDir::new("firewall-panel").kept();
        std::fs::create_dir_all(root.join("C/APPS")).unwrap();
        std::fs::write(root.join("C/APPS/REAL.EXE"), b"MZ").unwrap();
        let volume = Volume::Host(root.join("C"));
        let mut panel = panel_with(0);
        panel.begin_adding(Action::Allow);
        assert!(!panel.add(Some(&volume)), "just C:\\");
        assert!(panel.error.as_deref().unwrap().starts_with("Type the full path"));
        panel.adding.as_mut().unwrap().edit = Edit::new("C:\\APPS\\MISSING.EXE", false);
        assert!(!panel.add(Some(&volume)));
        assert_eq!(panel.error.as_deref(), Some("Cannot find the program 'C:\\APPS\\MISSING.EXE'."));
        panel.adding.as_mut().unwrap().edit = Edit::new("C:\\apps\\real.exe", false);
        assert!(panel.add(Some(&volume)));
        assert_eq!(panel.error, None);
        // Cancel leaves without adding.
        panel.begin_adding(Action::Block);
        let (x, y) = center(panel.cancel_rect());
        assert_eq!(panel.click(x, y, None), Outcome::Redraw);
        assert!(panel.adding.is_none());
        assert_eq!(panel.policy.rules.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn long_lists_scroll_to_the_selection() {
        let mut panel = panel_with(40);
        let visible = panel.visible_rows();
        assert!(visible < 40);
        assert!(panel.row_rect(visible).is_none());
        panel.key(Key::Up, Mods::default(), None);
        assert_eq!(panel.selected, Some(39));
        assert_eq!(panel.scroll, 40 - visible);
        assert!(panel.row_rect(39).is_some());
        panel.wheel(100);
        assert_eq!(panel.scroll, 0);
        panel.wheel(-100);
        assert_eq!(panel.scroll, 40 - visible);
    }

    #[test]
    fn the_caption_drags_the_panel() {
        let mut panel = panel_with(0);
        let caption = panel.caption_rect();
        let (x, y) = (caption.left + 50, caption.top + 5);
        assert_eq!(panel.click(x, y, None), Outcome::Nothing);
        assert!(panel.drag_to(x + 30, y + 20, (1024, 768)));
        assert_eq!((panel.rect.left, panel.rect.top), (caption.left - 3 + 30, caption.top - 3 + 20));
        let (x, y) = center(panel.close_rect());
        assert_eq!(panel.click(x, y, None), Outcome::Close);
    }

    #[test]
    fn a_policy_changed_elsewhere_keeps_the_selection() {
        let mut panel = panel_with(2);
        panel.selected = Some(1);
        let mut policy = panel.policy.clone();
        policy.rules.remove(0);
        panel.replace_policy(policy);
        assert_eq!(panel.selected, Some(0));
    }
}
