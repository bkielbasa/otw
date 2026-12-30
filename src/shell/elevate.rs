//! The User Account Control screen: "Do you want to allow this app to make
//! changes to your device?", over everything (programs are hidden and get
//! no input while it shows, as on Windows' secure desktop). An
//! administrator answers Yes or No; a standard user picks an administrator
//! and types their password, which the shell checks against the account
//! store. The logic is plain (keys and clicks in, a [`Request`] out).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::panel::Scale;
use super::{paint_edit_box_scaled, wrap_sized, Edit, Key, Look, Mods};
use crate::win32::gfx::Rect;
use crate::win32::prompt;
use crate::win32::theme;
use crate::win32::user::Painter;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// An administrator: Yes or No.
    Consent,
    /// A standard user: an administrator's name and password.
    Credentials,
}

/// What the screen asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Nothing,
    Redraw,
    /// Consent given.
    Yes,
    No,
    /// Check this administrator's password; Yes if it is right.
    Verify { name: String, password: String },
}

/// The buttons, Yes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Yes,
    No,
}

pub struct Screen {
    /// The prompt (`win32::prompt`) it answers.
    pub id: u64,
    pub mode: Mode,
    pub app_name: String,
    pub app_path: String,
    pub publisher: String,
    /// Credentials: the administrators to choose from.
    pub admins: Vec<String>,
    pub selected: usize,
    pub password: Edit,
    /// The button Enter presses (consent); No to start with, the safe one.
    pub focus: Button,
    pub error: Option<String>,
    /// Whether it was looked at and takes keys and presses (#3012; the
    /// shell asks it before [`Self::key`] and [`Self::click`]).
    pub(super) guard: super::question::Guard,
}

const CARD_WIDTH: i32 = 460;
const HEADER: i32 = 34;
const TILE_HEIGHT: i32 = 28;
const FIELD_HEIGHT: i32 = 26;
const BUTTON_WIDTH: i32 = 96;
const BUTTON_HEIGHT: i32 = 28;

pub struct Layout {
    pub card: Rect,
    pub tiles: Vec<Rect>,
    pub field: Option<Rect>,
    pub yes: Rect,
    pub no: Rect,
}

impl Screen {
    /// The screen for an elevation prompt; `admins` are the administrators
    /// a standard user may name.
    pub fn new(request: &prompt::Request, admins: Vec<String>) -> Self {
        let (admin, publisher) = match &request.kind {
            prompt::Kind::Elevation { admin, publisher, .. } => (*admin, publisher.clone()),
            prompt::Kind::Question | prompt::Kind::Change => (true, String::new()),
        };
        Self {
            id: request.id,
            mode: if admin { Mode::Consent } else { Mode::Credentials },
            app_name: request.app_name.clone(),
            app_path: request.app_path.clone(),
            publisher,
            admins,
            selected: 0,
            password: Edit::secret(),
            focus: Button::No,
            error: None,
            guard: super::question::Guard::new(),
        }
    }

    pub fn selected_admin(&self) -> Option<&str> {
        self.admins.get(self.selected).map(String::as_str)
    }

    /// The password was wrong: say so, and start it again.
    pub fn fail(&mut self, message: &str) {
        self.error = Some(message.into());
        self.password = Edit::secret();
    }

    /// The scale it is drawn at: the shell's (#1772).
    pub fn scale(&self) -> Scale {
        Scale::shell()
    }

    /// Where the password's text goes (painting, the caret, the pointer).
    pub fn field_look(&self, rect: Rect) -> Look {
        Look::scaled(rect, self.scale())
    }

    fn lines(&self) -> Vec<(String, u32, bool)> {
        let s = self.scale();
        let (width, size) = (s.px(CARD_WIDTH - 48), s.text(13));
        let fit = |text: &str| glyphs::fit_by(text, width, |t| glyphs::width_sized(t, false, size));
        let mut lines = Vec::new();
        for line in wrap_sized("Do you want to allow this app to make changes to your device?", width, false, size) {
            lines.push((line, theme::text(), true));
        }
        lines.push((String::new(), theme::text(), false));
        lines.push((fit(&self.app_name), theme::text(), true));
        lines.push((format!("Verified publisher: {}", if self.publisher.is_empty() { "Unknown" } else { &self.publisher }), theme::text_dim(), false));
        lines.push(("File origin: Hard drive on this computer".into(), theme::text_dim(), false));
        // Wrapped, not cut: what is asked can be long (an update
        // repository's address and key fingerprint, #1782).
        for line in wrap_sized(&format!("Program location: {}", self.app_path), width, false, size) {
            lines.push((line, theme::text_dim(), false));
        }
        if self.mode == Mode::Credentials {
            lines.push((String::new(), theme::text(), false));
            lines.push(("To continue, enter an admin user name and password.".into(), theme::text(), false));
        }
        lines
    }

    pub fn layout(&self, screen: (i32, i32)) -> Layout {
        self.layout_of(screen, self.lines().len())
    }

    /// The layout for `lines` lines of text (painting wraps them once).
    fn layout_of(&self, screen: (i32, i32), lines: usize) -> Layout {
        let s = self.scale();
        let lines = lines as i32;
        let credentials = self.mode == Mode::Credentials;
        let tiles = if credentials { self.admins.len() as i32 } else { 0 };
        let text_top = s.px(HEADER + 16) + lines * s.px(15) + s.px(12);
        let height = text_top + tiles * s.px(TILE_HEIGHT + 4) + if credentials { s.px(18 + FIELD_HEIGHT + 34) } else { 0 } + s.px(16 + BUTTON_HEIGHT + 16);
        let card_width = s.px(CARD_WIDTH);
        let card = Rect::sized((screen.0 - card_width) / 2, ((screen.1 - height) / 2).max(0), card_width, height);
        let inner = card.left + s.px(24);
        let width = card_width - s.px(48);
        let mut y = card.top + text_top;
        let mut tile_rects = Vec::new();
        for _ in 0..tiles {
            tile_rects.push(Rect::sized(inner, y, width, s.px(TILE_HEIGHT)));
            y += s.px(TILE_HEIGHT + 4);
        }
        let field = credentials.then(|| {
            y += s.px(18);
            let field = Rect::sized(inner, y, width, s.px(FIELD_HEIGHT));
            y += s.px(FIELD_HEIGHT + 34);
            field
        });
        y += s.px(16);
        let button = (s.px(BUTTON_WIDTH), s.px(BUTTON_HEIGHT));
        let no = Rect::sized(card.right - s.px(24) - button.0, y, button.0, button.1);
        let yes = no.offset(-(button.0 + s.px(8)), 0);
        Layout { card, tiles: tile_rects, field, yes, no }
    }

    fn press(&mut self, button: Button) -> Request {
        match (button, self.mode) {
            (Button::No, _) => Request::No,
            (Button::Yes, Mode::Consent) => Request::Yes,
            (Button::Yes, Mode::Credentials) => match self.selected_admin() {
                Some(name) => Request::Verify { name: name.into(), password: self.password.text.clone() },
                None => Request::Nothing,
            },
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Request {
        match (self.mode, key) {
            (_, Key::Escape) => return Request::No,
            (Mode::Consent, Key::Enter | Key::Char(' ')) => return self.press(self.focus),
            (Mode::Consent, Key::Char('y' | 'Y')) => return Request::Yes,
            (Mode::Consent, Key::Char('n' | 'N')) => return Request::No,
            (Mode::Consent, Key::Tab | Key::Left | Key::Right) => {
                self.focus = if self.focus == Button::Yes { Button::No } else { Button::Yes };
                return Request::Redraw;
            }
            (Mode::Consent, _) => return Request::Nothing,
            (Mode::Credentials, Key::Enter) => return self.press(Button::Yes),
            (Mode::Credentials, Key::Char('y' | 'Y')) if mods.alt => return self.press(Button::Yes),
            (Mode::Credentials, Key::Char('n' | 'N')) if mods.alt => return Request::No,
            (Mode::Credentials, Key::Up | Key::Down) if !self.admins.is_empty() => {
                let n = self.admins.len();
                let next = if key == Key::Up { (self.selected + n - 1) % n } else { (self.selected + 1) % n };
                self.choose(next);
                return Request::Redraw;
            }
            _ => {}
        }
        if self.password.key(key, mods) {
            if !matches!(key, Key::Left | Key::Right | Key::Home | Key::End) {
                self.error = None;
            }
            return Request::Redraw;
        }
        Request::Nothing
    }

    fn choose(&mut self, index: usize) {
        if index != self.selected {
            self.selected = index;
            self.password = Edit::secret();
            self.error = None;
        }
    }

    pub fn click(&mut self, x: i32, y: i32, screen: (i32, i32)) -> Request {
        let layout = self.layout(screen);
        if let Some(index) = layout.tiles.iter().position(|r| r.contains(x, y)) {
            self.choose(index);
            return Request::Redraw;
        }
        if layout.yes.contains(x, y) {
            return self.press(Button::Yes);
        }
        if layout.no.contains(x, y) {
            return self.press(Button::No);
        }
        Request::Nothing
    }

    pub fn paint(&self, p: &mut Painter<'_>, screen: (i32, i32)) {
        // The desktop dimmed: nothing behind takes part.
        for y in 0..screen.1 {
            let shade = theme::desktop_shade(y, screen.1.max(1));
            let dim = ((shade >> 16 & 0xFF) / 3) << 16 | ((shade >> 8 & 0xFF) / 3) << 8 | (shade & 0xFF) / 3;
            p.hline(0, screen.0, y, dim);
        }
        let lines = self.lines();
        let layout = self.layout_of(screen, lines.len());
        let s = self.scale();
        let size = s.text(13);
        let card = layout.card;
        theme::rounded_box(p, card, s.px(8), theme::surface(), theme::border());
        let header = Rect::new(card.left + 1, card.top + 1, card.right - 1, card.top + s.px(HEADER));
        theme::rounded(p, header, s.px(7), theme::accent_strong());
        p.fill(Rect::new(header.left, header.bottom - s.px(8), header.right, header.bottom), theme::accent_strong());
        p.utext_sized(card.left + s.px(24), card.top + s.px(10), "User Account Control", 0xFFFFFF, true, size);
        let inner = card.left + s.px(24);
        let width = card.width() - s.px(48);
        for (index, (line, color, bold)) in lines.iter().enumerate() {
            p.utext_sized(inner, card.top + s.px(HEADER + 16) + index as i32 * s.px(15), line, *color, *bold, size);
        }
        for (index, (name, rect)) in self.admins.iter().zip(&layout.tiles).enumerate() {
            if index == self.selected {
                theme::rounded(p, *rect, s.px(4), theme::selection());
            } else {
                theme::rounded_box(p, *rect, s.px(4), theme::raised(), theme::border());
            }
            let text_y = rect.top + (rect.height() - size) / 2;
            p.utext_sized(rect.left + s.px(10), text_y, name, theme::text(), false, size);
            let note = "Administrator";
            p.utext_sized(rect.right - s.px(8) - glyphs::width_sized(note, false, size), text_y, note, theme::text_dim(), false, size);
        }
        if let Some(field) = layout.field {
            p.utext_sized(field.left, field.top - s.px(16), "Password", theme::text_dim(), false, size);
            paint_edit_box_scaled(p, field, &self.password, false, s);
            if let Some(error) = &self.error {
                for (i, line) in wrap_sized(error, width, false, size).iter().take(2).enumerate() {
                    p.utext_sized(inner, field.bottom + s.px(6) + s.px(14) * i as i32, line, theme::error(), false, size);
                }
            }
        }
        for (button, rect, label) in [(Button::Yes, layout.yes, "Yes"), (Button::No, layout.no, "No")] {
            let default = match self.mode {
                Mode::Consent => self.focus == button,
                Mode::Credentials => button == Button::Yes,
            };
            if default {
                theme::rounded(p, rect, s.px(4), theme::accent_strong());
            } else {
                theme::rounded_box(p, rect, s.px(4), theme::raised(), theme::border());
            }
            let text = label;
            p.utext_sized(rect.left + (rect.width() - glyphs::width_sized(text, false, size)) / 2, rect.top + (rect.height() - size) / 2, text, if default { 0xFFFFFF } else { theme::text() }, false, size);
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

    fn request(admin: bool) -> prompt::Request {
        prompt::Request {
            id: 7,
            title: "User Account Control".into(),
            text: String::new(),
            app_name: "Setup".into(),
            app_path: "C:\\SETUP.EXE".into(),
            choices: ["Yes".into(), "No".into()],
            kind: prompt::Kind::Elevation { user: "U".into(), admin, publisher: "Unknown".into() },
        }
    }

    fn type_text(screen: &mut Screen, text: &str) {
        for ch in text.chars() {
            screen.key(Key::Char(ch), Mods::default());
        }
    }

    #[test]
    fn the_screen_is_laid_out_at_the_shells_scale_and_clicked_where_drawn() {
        use crate::win32::dpi;
        let screen_size = (1920, 1080);
        let whole = Rect::new(0, 0, screen_size.0, screen_size.1);
        dpi::set_shell_dpi(96);
        let at_100 = Screen::new(&request(false), vec!["Admin".into()]).layout(screen_size);
        assert_eq!((at_100.card.width(), at_100.no.width(), at_100.no.height()), (CARD_WIDTH, BUTTON_WIDTH, BUTTON_HEIGHT));
        for (dpi, percent) in [(120, 125), (144, 150)] {
            dpi::set_shell_dpi(dpi);
            let mut screen = Screen::new(&request(false), vec!["Admin".into(), "Other".into()]);
            let l = screen.layout(screen_size);
            assert_eq!(l.card.width(), CARD_WIDTH * percent / 100);
            let field = l.field.unwrap();
            assert_eq!(field.height(), dpi::scale(FIELD_HEIGHT, dpi));
            assert_eq!(screen.field_look(field).size, dpi::scale(13, dpi), "the message font's size");
            for r in l.tiles.iter().chain([&field, &l.yes, &l.no]) {
                assert_eq!(r.intersect(&l.card), *r, "{r:?} in the card at {dpi}");
            }
            assert_eq!(l.card.intersect(&whole), l.card);
            let other = l.tiles[1];
            screen.click(other.right - 1, other.bottom - 1, screen_size);
            assert_eq!(screen.selected, 1);
            assert_eq!(screen.click(l.no.right - 1, l.no.bottom - 1, screen_size), Request::No);
        }
        dpi::set_shell_dpi(96);
    }

    #[test]
    fn administrators_consent_and_no_is_the_default() {
        let mut screen = Screen::new(&request(true), Vec::new());
        assert_eq!(screen.mode, Mode::Consent);
        assert!(screen.layout((1024, 768)).field.is_none());
        assert_eq!(screen.key(Key::Enter, Mods::default()), Request::No);
        assert_eq!(screen.key(Key::Tab, Mods::default()), Request::Redraw);
        assert_eq!(screen.focus, Button::Yes);
        assert_eq!(screen.key(Key::Enter, Mods::default()), Request::Yes);
        assert_eq!(screen.key(Key::Char('n'), Mods::default()), Request::No);
        assert_eq!(screen.key(Key::Char('y'), Mods::default()), Request::Yes);
        assert_eq!(screen.key(Key::Escape, Mods::default()), Request::No);
        let layout = screen.layout((1024, 768));
        assert!(layout.yes.right <= layout.no.left);
        assert_eq!(screen.click(layout.yes.left + 2, layout.yes.top + 2, (1024, 768)), Request::Yes);
        assert_eq!(screen.click(layout.no.left + 2, layout.no.top + 2, (1024, 768)), Request::No);
        assert_eq!(screen.click(0, 0, (1024, 768)), Request::Nothing);
    }

    #[test]
    fn a_long_request_wraps_and_none_of_it_is_cut_off() {
        // #1782: adding an update repository names its address and key.
        let mut long = request(true);
        long.app_path = String::from("Adds the update repository Dev PC, key 82e0 ada2 8b11 c098 (http://192.168.1.3:8765/releases)");
        let screen = Screen::new(&long, Vec::new());
        let lines: Vec<String> = screen.lines().into_iter().map(|(text, _, _)| text).collect();
        let shown = lines.join(" ");
        assert!(shown.contains("82e0 ada2 8b11 c098") && shown.contains("8765/releases)"), "{lines:?}");
        let width = CARD_WIDTH - 48;
        assert!(lines.iter().all(|l| glyphs::width(l) <= width), "{lines:?}");
        // The card grows by the lines.
        assert!(screen.layout((1024, 768)).card.height() > Screen::new(&request(true), Vec::new()).layout((1024, 768)).card.height());
    }

    #[test]
    fn standard_users_name_an_administrator_and_type_the_password() {
        let mut screen = Screen::new(&request(false), vec!["Alice".into(), "Carol".into()]);
        assert_eq!(screen.mode, Mode::Credentials);
        type_text(&mut screen, "secret");
        assert_eq!(screen.key(Key::Enter, Mods::default()), Request::Verify { name: "Alice".into(), password: "secret".into() });
        screen.fail("The user name or password is incorrect.");
        assert!(screen.password.text.is_empty() && screen.error.is_some());
        // Typing clears the complaint; another administrator starts afresh.
        type_text(&mut screen, "x");
        assert!(screen.error.is_none());
        assert_eq!(screen.key(Key::Down, Mods::default()), Request::Redraw);
        assert_eq!(screen.selected_admin(), Some("Carol"));
        assert!(screen.password.text.is_empty());
        // 'y' and 'n' are part of the password here.
        type_text(&mut screen, "yn");
        assert_eq!(screen.password.text, "yn");
        let layout = screen.layout((1024, 768));
        assert_eq!(layout.tiles.len(), 2);
        assert_eq!(screen.click(layout.tiles[0].left + 3, layout.tiles[0].top + 3, (1024, 768)), Request::Redraw);
        assert_eq!(screen.selected_admin(), Some("Alice"));
        type_text(&mut screen, "pw");
        assert_eq!(screen.click(layout.yes.left + 2, layout.yes.top + 2, (1024, 768)), Request::Verify { name: "Alice".into(), password: "pw".into() });
        assert_eq!(screen.key(Key::Escape, Mods::default()), Request::No);
    }

    #[test]
    fn it_paints_over_the_whole_screen() {
        let screen = Screen::new(&request(false), vec!["Alice".into()]);
        let mut surface = crate::win32::gfx::Surface::new(800, 600, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        screen.paint(&mut p, (800, 600));
        let card = screen.layout((800, 600)).card;
        assert!(card.left > 0 && card.right < 800 && card.bottom <= 600);
        assert_eq!(surface.get(card.left + 30, card.top + 4), Some(theme::accent_strong()));
    }
}
