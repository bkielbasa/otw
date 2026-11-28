//! The screens before the desktop: making the first account (an
//! administrator) on a computer that has none, logging on (pick a user,
//! type the password), and the locked screen. Dark and minimal like the
//! rest of the shell. The logic is plain (keys and clicks in, a
//! [`Request`] out); the shell checks passwords against the account store.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{bytes, paint_edit_box, Edit, Key, Mods};
use crate::win32::gfx::Rect;
use crate::win32::security::accounts;
use crate::win32::theme;
use crate::win32::user::{text_width, Painter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// No accounts yet: make the first, an administrator.
    Setup,
    LogOn,
    /// The user's session goes on behind; only their password opens it.
    Locked,
}

/// A user on the log-on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub name: String,
    pub admin: bool,
}

/// What the screen asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Nothing,
    Redraw,
    /// Make the first account and log on as it.
    Create { name: String, password: String },
    /// Check this password (log on, or unlock).
    LogOn { name: String, password: String },
    ShutDown,
}

pub struct Login {
    pub mode: Mode,
    pub users: Vec<Tile>,
    pub selected: usize,
    /// Setup: name, password, confirmation. Otherwise: the password.
    pub fields: Vec<Edit>,
    pub focus: usize,
    pub error: Option<String>,
    /// The empty password was pointed out once; Enter again accepts it.
    empty_warned: bool,
}

const CARD_WIDTH: i32 = 360;
const FIELD_HEIGHT: i32 = 26;
const TILE_HEIGHT: i32 = 30;
const BUTTON_WIDTH: i32 = 96;

/// Where things are on the screen.
pub struct Layout {
    pub card: Rect,
    pub tiles: Vec<Rect>,
    pub fields: Vec<Rect>,
    pub button: Rect,
    pub shut_down: Rect,
}

impl Login {
    pub fn setup() -> Self {
        Self { mode: Mode::Setup, users: Vec::new(), selected: 0, fields: vec![Edit::default(), Edit::default(), Edit::default()], focus: 0, error: None, empty_warned: false }
    }

    pub fn log_on(users: Vec<Tile>) -> Self {
        Self { mode: Mode::LogOn, users, selected: 0, fields: vec![Edit::default()], focus: 0, error: None, empty_warned: false }
    }

    pub fn locked(user: Tile) -> Self {
        Self { mode: Mode::Locked, users: vec![user], selected: 0, fields: vec![Edit::default()], focus: 0, error: None, empty_warned: false }
    }

    pub fn selected_user(&self) -> Option<&Tile> {
        self.users.get(self.selected)
    }

    /// The check failed: say why, and start the password again.
    pub fn fail(&mut self, message: &str) {
        self.error = Some(message.to_string());
        if self.mode != Mode::Setup {
            self.fields[0] = Edit::default();
            self.focus = 0;
        }
    }

    fn title(&self) -> &'static str {
        match self.mode {
            Mode::Setup => "Welcome to OTW",
            Mode::LogOn => "Log on to OTW",
            Mode::Locked => "This computer is locked",
        }
    }

    fn subtitle(&self) -> String {
        match self.mode {
            Mode::Setup => "Create the first account. It will be an administrator.".into(),
            Mode::LogOn => "Choose your account and type its password.".into(),
            Mode::Locked => format!("Only {} can unlock it. Type the password.", self.selected_user().map_or("", |u| u.name.as_str())),
        }
    }

    fn labels(&self) -> &'static [&'static str] {
        match self.mode {
            Mode::Setup => &["User name", "Password", "Confirm password"],
            _ => &["Password"],
        }
    }

    fn button_label(&self) -> &'static str {
        match self.mode {
            Mode::Setup => "Create",
            Mode::LogOn => "Log on",
            Mode::Locked => "Unlock",
        }
    }

    pub fn layout(&self, screen: (i32, i32)) -> Layout {
        let tiles = if self.mode == Mode::LogOn { self.users.len() as i32 } else { 0 };
        let fields = self.fields.len() as i32;
        let height = 24 + 26 + 30 + tiles * (TILE_HEIGHT + 4) + if tiles > 0 { 10 } else { 0 } + fields * (18 + FIELD_HEIGHT + 8) + 36 + 30 + 20;
        let card = Rect::sized((screen.0 - CARD_WIDTH) / 2, ((screen.1 - height) / 2).max(0), CARD_WIDTH, height);
        let inner = card.left + 24;
        let width = CARD_WIDTH - 48;
        let mut y = card.top + 24 + 26 + 30;
        let mut tile_rects = Vec::new();
        for _ in 0..tiles {
            tile_rects.push(Rect::sized(inner, y, width, TILE_HEIGHT));
            y += TILE_HEIGHT + 4;
        }
        if tiles > 0 {
            y += 10;
        }
        let mut field_rects = Vec::new();
        for _ in 0..fields {
            y += 18;
            field_rects.push(Rect::sized(inner, y, width, FIELD_HEIGHT));
            y += FIELD_HEIGHT + 8;
        }
        y += 36;
        let button = Rect::sized(card.right - 24 - BUTTON_WIDTH, y, BUTTON_WIDTH, 26);
        let shut_down = Rect::sized(screen.0 - 120, screen.1 - 44, 104, 28);
        Layout { card, tiles: tile_rects, fields: field_rects, button, shut_down }
    }

    /// Check what was typed and make the request for it.
    fn submit(&mut self) -> Request {
        match self.mode {
            Mode::Setup => {
                let name = match accounts::validate_name(&self.fields[0].text) {
                    Ok(name) => name,
                    Err(error) => {
                        self.error = Some(error.to_string());
                        self.focus = 0;
                        return Request::Redraw;
                    }
                };
                let (password, confirm) = (self.fields[1].text.clone(), self.fields[2].text.clone());
                if password != confirm {
                    self.error = Some("The passwords do not match. Type them again.".into());
                    self.fields[1] = Edit::default();
                    self.fields[2] = Edit::default();
                    self.focus = 1;
                    return Request::Redraw;
                }
                if password.is_empty() && !self.empty_warned {
                    self.empty_warned = true;
                    self.error = Some("Without a password anyone can use this account. Press Enter again to go on without one.".into());
                    self.focus = 1;
                    return Request::Redraw;
                }
                Request::Create { name, password }
            }
            Mode::LogOn | Mode::Locked => match self.selected_user() {
                Some(user) => Request::LogOn { name: user.name.clone(), password: self.fields[0].text.clone() },
                None => Request::Nothing,
            },
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Request {
        match key {
            Key::Enter => return self.submit(),
            Key::Tab => {
                let n = self.fields.len();
                self.focus = if mods.shift { (self.focus + n - 1) % n } else { (self.focus + 1) % n };
                return Request::Redraw;
            }
            Key::Up | Key::Down if self.mode == Mode::LogOn && !self.users.is_empty() => {
                let n = self.users.len();
                let next = if key == Key::Up { (self.selected + n - 1) % n } else { (self.selected + 1) % n };
                self.choose(next);
                return Request::Redraw;
            }
            _ => {}
        }
        if self.fields[self.focus].key(key, mods) {
            // Typing again: the last complaint is about what was there.
            if !matches!(key, Key::Left | Key::Right | Key::Home | Key::End) {
                self.error = None;
                if self.focus > 0 {
                    self.empty_warned = false;
                }
            }
            return Request::Redraw;
        }
        Request::Nothing
    }

    fn choose(&mut self, index: usize) {
        if index != self.selected {
            self.selected = index;
            self.fields[0] = Edit::default();
            self.error = None;
        }
        self.focus = 0;
    }

    pub fn click(&mut self, x: i32, y: i32, screen: (i32, i32)) -> Request {
        let layout = self.layout(screen);
        if let Some(index) = layout.tiles.iter().position(|r| r.contains(x, y)) {
            self.choose(index);
            return Request::Redraw;
        }
        if let Some(index) = layout.fields.iter().position(|r| r.contains(x, y)) {
            self.focus = index;
            return Request::Redraw;
        }
        if layout.button.contains(x, y) {
            return self.submit();
        }
        if layout.shut_down.contains(x, y) {
            return Request::ShutDown;
        }
        Request::Nothing
    }

    pub fn paint(&self, p: &mut Painter<'_>, screen: (i32, i32)) {
        for y in 0..screen.1 {
            p.hline(0, screen.0, y, theme::desktop_shade(y, screen.1.max(1)));
        }
        let layout = self.layout(screen);
        let card = layout.card;
        theme::rounded_box(p, card, 8, theme::SURFACE, theme::BORDER);
        let (inner, width) = (card.left + 24, CARD_WIDTH - 48);
        p.text(inner, card.top + 24, &bytes(self.title()), theme::TEXT, true);
        for (i, line) in super::wrap(&self.subtitle(), width).iter().take(2).enumerate() {
            p.text(inner, card.top + 24 + 22 + i as i32 * 14, &bytes(line), theme::TEXT_DIM, false);
        }
        for (index, (user, rect)) in self.users.iter().zip(&layout.tiles).enumerate() {
            let selected = index == self.selected;
            if selected {
                theme::rounded(p, *rect, 4, theme::SELECTION);
            } else {
                theme::rounded_box(p, *rect, 4, theme::RAISED, theme::BORDER);
            }
            // The user's initial in a small badge.
            let badge = Rect::sized(rect.left + 6, rect.top + 5, 20, 20);
            theme::rounded(p, badge, 10, if selected { theme::ACCENT_STRONG } else { theme::BORDER });
            let initial = bytes(&user.name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default());
            p.text(badge.left + (20 - text_width(&initial)) / 2, badge.top + 3, &initial, theme::TEXT, true);
            p.text(rect.left + 34, rect.top + 8, &bytes(&user.name), theme::TEXT, false);
            if user.admin {
                let note = bytes("Administrator");
                p.text(rect.right - 8 - text_width(&note), rect.top + 8, &note, theme::TEXT_DIM, false);
            }
        }
        for (index, ((label, rect), edit)) in self.labels().iter().zip(&layout.fields).zip(&self.fields).enumerate() {
            p.text(rect.left, rect.top - 16, &bytes(label), theme::TEXT_DIM, false);
            let secret = self.mode != Mode::Setup || index > 0;
            let shown = if secret {
                let mut masked = edit.clone();
                masked.text = "\u{2022}".repeat(edit.text.chars().count());
                masked.caret = masked.text.len();
                masked.all = false;
                masked
            } else {
                edit.clone()
            };
            if index == self.focus {
                paint_edit_box(p, *rect, &shown, false);
            } else {
                theme::rounded_box(p, *rect, 3, theme::WELL, theme::BORDER);
                p.text(rect.left + 5, rect.top + (rect.height() - 13) / 2, &bytes(&shown.text), theme::TEXT, false);
            }
        }
        if let Some(error) = &self.error {
            for (i, line) in super::wrap(error, width).iter().take(2).enumerate() {
                p.text(inner, layout.button.top - 38 + 14 * i as i32, &bytes(line), 0xFF7B72, false);
            }
        }
        theme::rounded(p, layout.button, 4, theme::ACCENT_STRONG);
        let label = bytes(self.button_label());
        p.text(layout.button.left + (BUTTON_WIDTH - text_width(&label)) / 2, layout.button.top + 6, &label, 0xFFFFFF, false);
        theme::rounded_box(p, layout.shut_down, 4, theme::RAISED, theme::BORDER);
        let label = bytes("Shut down");
        p.text(layout.shut_down.left + (layout.shut_down.width() - text_width(&label)) / 2, layout.shut_down.top + 7, &label, theme::TEXT, false);
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn type_text(login: &mut Login, text: &str) {
        for ch in text.chars() {
            login.key(Key::Char(ch), Mods::default());
        }
    }

    fn enter(login: &mut Login) -> Request {
        login.key(Key::Enter, Mods::default())
    }

    #[test]
    fn setup_asks_for_a_name_and_a_password_twice() {
        let mut login = Login::setup();
        assert!(matches!(enter(&mut login), Request::Redraw));
        assert!(login.error.as_deref().unwrap().contains("user name"));
        type_text(&mut login, "Alice");
        assert!(login.error.is_none(), "typing clears the complaint");
        login.key(Key::Tab, Mods::default());
        type_text(&mut login, "secret");
        login.key(Key::Tab, Mods::default());
        type_text(&mut login, "secreT");
        assert_eq!(enter(&mut login), Request::Redraw);
        assert!(login.error.as_deref().unwrap().contains("do not match"));
        assert_eq!(login.focus, 1);
        assert!(login.fields[1].text.is_empty() && login.fields[2].text.is_empty());
        type_text(&mut login, "secret");
        login.key(Key::Tab, Mods::default());
        type_text(&mut login, "secret");
        assert_eq!(enter(&mut login), Request::Create { name: "Alice".into(), password: "secret".into() });
    }

    #[test]
    fn an_empty_password_is_allowed_after_a_warning() {
        let mut login = Login::setup();
        type_text(&mut login, "Bob");
        assert_eq!(enter(&mut login), Request::Redraw);
        assert!(login.error.as_deref().unwrap().contains("anyone"));
        assert_eq!(enter(&mut login), Request::Create { name: "Bob".into(), password: String::new() });
    }

    #[test]
    fn bad_names_are_refused() {
        let mut login = Login::setup();
        type_text(&mut login, "a:b");
        assert_eq!(enter(&mut login), Request::Redraw);
        assert!(login.error.as_deref().unwrap().contains("':'"));
    }

    #[test]
    fn log_on_picks_a_user_and_sends_the_password() {
        let mut login = Login::log_on(vec![Tile { name: "Alice".into(), admin: true }, Tile { name: "Bob".into(), admin: false }]);
        type_text(&mut login, "x");
        login.key(Key::Down, Mods::default());
        assert_eq!(login.selected, 1);
        assert!(login.fields[0].text.is_empty(), "another user starts with an empty password");
        type_text(&mut login, "pw");
        assert_eq!(enter(&mut login), Request::LogOn { name: "Bob".into(), password: "pw".into() });
        login.fail("The password is incorrect. Try again.");
        assert!(login.fields[0].text.is_empty());
        assert!(login.error.is_some());
        // Clicking a tile chooses it.
        let layout = login.layout((1024, 768));
        let tile = layout.tiles[0];
        assert_eq!(login.click(tile.left + 5, tile.top + 5, (1024, 768)), Request::Redraw);
        assert_eq!(login.selected, 0);
        let button = login.layout((1024, 768)).button;
        assert!(matches!(login.click(button.left + 2, button.top + 2, (1024, 768)), Request::LogOn { .. }));
    }

    #[test]
    fn the_locked_screen_is_for_its_user_only() {
        let mut login = Login::locked(Tile { name: "Alice".into(), admin: true });
        login.key(Key::Down, Mods::default());
        assert_eq!(login.selected, 0);
        assert!(login.layout((800, 600)).tiles.is_empty());
        type_text(&mut login, "pw");
        assert_eq!(enter(&mut login), Request::LogOn { name: "Alice".into(), password: "pw".into() });
        let shut = login.layout((800, 600)).shut_down;
        assert_eq!(login.click(shut.left + 1, shut.top + 1, (800, 600)), Request::ShutDown);
    }
}
