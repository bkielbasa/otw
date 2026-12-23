//! The screens before the desktop: making the first account (an
//! administrator) on a computer that has none, logging on (pick a user,
//! type the password), and the locked screen. Dark and minimal like the
//! rest of the shell. The logic is plain (keys and clicks in, a
//! [`Request`] out); the shell checks passwords against the account store.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::panel::Scale;
use super::{paint_edit_box_scaled, Edit, Key, Look, Mods};
use crate::win32::gfx::Rect;
use crate::win32::security::accounts;
use crate::win32::theme;
use crate::win32::user::Painter;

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
        Self { mode: Mode::Setup, users: Vec::new(), selected: 0, fields: vec![Edit::default(), Edit::secret(), Edit::secret()], focus: 0, error: None, empty_warned: false }
    }

    pub fn log_on(users: Vec<Tile>) -> Self {
        Self { mode: Mode::LogOn, users, selected: 0, fields: vec![Edit::secret()], focus: 0, error: None, empty_warned: false }
    }

    pub fn locked(user: Tile) -> Self {
        Self { mode: Mode::Locked, users: vec![user], selected: 0, fields: vec![Edit::secret()], focus: 0, error: None, empty_warned: false }
    }

    pub fn selected_user(&self) -> Option<&Tile> {
        self.users.get(self.selected)
    }

    /// The check failed: say why, and start the password again.
    pub fn fail(&mut self, message: &str) {
        self.error = Some(message.to_string());
        if self.mode != Mode::Setup {
            self.fields[0] = Edit::secret();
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

    /// The scale the screen is drawn at: the shell's (#1772).
    pub fn scale(&self) -> Scale {
        Scale::shell()
    }

    /// Where a field's text goes (painting, the caret, the pointer).
    pub fn field_look(&self, rect: Rect) -> Look {
        Look::scaled(rect, self.scale())
    }

    pub fn layout(&self, screen: (i32, i32)) -> Layout {
        let s = self.scale();
        let tiles = if self.mode == Mode::LogOn { self.users.len() as i32 } else { 0 };
        let fields = self.fields.len() as i32;
        let card_width = s.px(CARD_WIDTH);
        let height = s.px(24 + 26 + 30) + tiles * s.px(TILE_HEIGHT + 4) + if tiles > 0 { s.px(10) } else { 0 } + fields * s.px(18 + FIELD_HEIGHT + 8) + s.px(36 + 30 + 20);
        let card = Rect::sized((screen.0 - card_width) / 2, ((screen.1 - height) / 2).max(0), card_width, height);
        let inner = card.left + s.px(24);
        let width = card_width - s.px(48);
        let mut y = card.top + s.px(24 + 26 + 30);
        let mut tile_rects = Vec::new();
        for _ in 0..tiles {
            tile_rects.push(Rect::sized(inner, y, width, s.px(TILE_HEIGHT)));
            y += s.px(TILE_HEIGHT + 4);
        }
        if tiles > 0 {
            y += s.px(10);
        }
        let mut field_rects = Vec::new();
        for _ in 0..fields {
            y += s.px(18);
            field_rects.push(Rect::sized(inner, y, width, s.px(FIELD_HEIGHT)));
            y += s.px(FIELD_HEIGHT + 8);
        }
        y += s.px(36);
        let button = Rect::sized(card.right - s.px(24) - s.px(BUTTON_WIDTH), y, s.px(BUTTON_WIDTH), s.px(26));
        let shut_down = Rect::sized(screen.0 - s.px(120), screen.1 - s.px(44), s.px(104), s.px(28));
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
                    self.fields[1] = Edit::secret();
                    self.fields[2] = Edit::secret();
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
            self.fields[0] = Edit::secret();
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
        let s = self.scale();
        let size = s.text(13);
        let w = |text: &str, bold: bool| glyphs::width_sized(text, bold, size);
        let card = layout.card;
        theme::rounded_box(p, card, s.px(8), theme::surface(), theme::border());
        let (inner, width) = (card.left + s.px(24), card.width() - s.px(48));
        p.utext_sized(inner, card.top + s.px(24), self.title(), theme::text(), true, size);
        for (i, line) in super::wrap_sized(&self.subtitle(), width, false, size).iter().take(2).enumerate() {
            p.utext_sized(inner, card.top + s.px(24 + 22) + i as i32 * s.px(14), line, theme::text_dim(), false, size);
        }
        for (index, (user, rect)) in self.users.iter().zip(&layout.tiles).enumerate() {
            let selected = index == self.selected;
            if selected {
                theme::rounded(p, *rect, s.px(4), theme::selection());
            } else {
                theme::rounded_box(p, *rect, s.px(4), theme::raised(), theme::border());
            }
            // The user's initial in a small badge.
            let side = s.px(20);
            let badge = Rect::sized(rect.left + s.px(6), rect.top + (rect.height() - side) / 2, side, side);
            theme::rounded(p, badge, side / 2, if selected { theme::accent_strong() } else { theme::border() });
            let initial = String::from(&user.name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default());
            p.utext_sized(badge.left + (side - w(&initial, true)) / 2, badge.top + (side - size) / 2, &initial, theme::text(), true, size);
            let text_y = rect.top + (rect.height() - size) / 2;
            p.utext_sized(rect.left + s.px(34), text_y, &user.name, theme::text(), false, size);
            if user.admin {
                let note = String::from("Administrator");
                p.utext_sized(rect.right - s.px(8) - w(&note, false), text_y, &note, theme::text_dim(), false, size);
            }
        }
        for (index, ((label, rect), edit)) in self.labels().iter().zip(&layout.fields).zip(&self.fields).enumerate() {
            p.utext_sized(rect.left, rect.top - s.px(16), label, theme::text_dim(), false, size);
            if index == self.focus {
                paint_edit_box_scaled(p, *rect, edit, false, s);
            } else {
                theme::rounded_box(p, *rect, s.px(3), theme::well(), theme::border());
                let look = self.field_look(*rect);
                p.utext_sized(look.x, look.y, &edit.shown(), theme::text(), false, size);
            }
        }
        if let Some(error) = &self.error {
            for (i, line) in super::wrap_sized(error, width, false, size).iter().take(2).enumerate() {
                p.utext_sized(inner, layout.button.top - s.px(38) + s.px(14) * i as i32, line, theme::error(), false, size);
            }
        }
        for (rect, label, fill, colour) in [
            (layout.button, self.button_label(), Some(theme::accent_strong()), 0xFFFFFF),
            (layout.shut_down, "Shut down", None, theme::text()),
        ] {
            match fill {
                Some(fill) => theme::rounded(p, rect, s.px(4), fill),
                None => theme::rounded_box(p, rect, s.px(4), theme::raised(), theme::border()),
            }
            let label = String::from(label);
            p.utext_sized(rect.left + (rect.width() - w(&label, false)) / 2, rect.top + (rect.height() - size) / 2, &label, colour, false, size);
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
    fn the_screens_are_laid_out_at_the_shells_scale_and_clicked_where_drawn() {
        use crate::win32::dpi;
        let users = vec![Tile { name: "Alice".into(), admin: true }, Tile { name: "Bob".into(), admin: false }];
        // 100 %: as it always was.
        dpi::set_shell_dpi(96);
        let login = Login::log_on(users.clone());
        let at_100 = login.layout((1024, 768));
        assert_eq!(at_100.card.width(), CARD_WIDTH);
        assert_eq!(at_100.tiles[0].height(), TILE_HEIGHT);
        assert_eq!(at_100.shut_down, Rect::sized(1024 - 120, 768 - 44, 104, 28));
        assert_eq!(login.field_look(at_100.fields[0]).size, 13);
        for (dpi, percent) in [(120, 125), (144, 150)] {
            dpi::set_shell_dpi(dpi);
            for mut login in [Login::setup(), Login::log_on(users.clone()), Login::locked(users[0].clone())] {
                let screen = (1920, 1080);
                let l = login.layout(screen);
                assert_eq!(l.card.width(), CARD_WIDTH * percent / 100, "{dpi}");
                let whole = Rect::new(0, 0, screen.0, screen.1);
                for r in l.tiles.iter().chain(&l.fields).chain([&l.card, &l.button, &l.shut_down]) {
                    assert_eq!(r.intersect(&whole), *r, "{r:?} on the screen at {dpi}");
                }
                for r in l.tiles.iter().chain(&l.fields).chain([&l.button]) {
                    assert!(r.left >= l.card.left && r.right <= l.card.right && r.top >= l.card.top && r.bottom <= l.card.bottom, "{r:?} in the card");
                }
                assert_eq!(l.fields[0].height(), dpi::scale(FIELD_HEIGHT, dpi));
                // The text in the programs' message font's size at this DPI.
                assert_eq!(login.field_look(l.fields[0]).size, dpi::scale(13, dpi));
                // Clicks land on what is drawn: the last field's bottom
                // right pixel focuses it, the button's corner presses it.
                let last = *l.fields.last().unwrap();
                assert_eq!(login.click(last.right - 1, last.bottom - 1, screen), Request::Redraw);
                assert_eq!(login.focus, l.fields.len() - 1);
                assert_eq!(login.click(l.shut_down.right - 1, l.shut_down.bottom - 1, screen), Request::ShutDown);
                if let Some(tile) = l.tiles.last() {
                    login.click(tile.right - 1, tile.bottom - 1, screen);
                    assert_eq!(login.selected, l.tiles.len() - 1);
                }
            }
        }
        dpi::set_shell_dpi(96);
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
