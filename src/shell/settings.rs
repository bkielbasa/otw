//! The Settings window: one place to change the profile and the computer.
//! A list of sections on the left, the chosen section on the right. The
//! sections that change the computer for everyone (the user accounts, the
//! firewall) open only with an administrator's rights: until the user
//! agrees on the User Account Control screen, they show what they are and
//! a "Change settings" button that asks.
//!
//! The administrators' sections are the existing panels ([`users`],
//! [`firewall`]) shown as pages (`embed`). Layout and behaviour are plain
//! functions of the window's state; the shell glue (opening, elevation,
//! input) is the `impl Shell` part; drawing is last.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::icons::{self, Art};
use super::{about, account, apps, bluetooth, datetime, display, fit, firewall, network, notify_page, personalise, sound, taskbar, updates, users, Button, Edit, Focus, Key, Mods, Pending, Shell, CAPTION, CAPTION_BUTTON, taskbar_height};
use crate::win32::adapter;
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::{Painter, Zoom};
use super::panel::Scale;

const WIDTH: i32 = 840;
const HEIGHT: i32 = 560;
/// The smallest the window gets when resized.
pub const MIN_SIZE: (i32, i32) = (620, 420);
/// The width of the list of sections.
const NAV: i32 = 200;
const NAV_ROW: i32 = 30;
/// The shortest a row of the list gets (its 16-pixel icon and a margin)
/// when the window is too short for every section at [`NAV_ROW`].
const NAV_ROW_MIN: i32 = 20;
/// Above the first row of the list, and below the last.
const NAV_PAD: i32 = 12;
const BUTTON_H: i32 = 23;

/// A page of the Settings window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    /// The account logged on: its password.
    Account,
    /// The desktop's background.
    Personalise,
    /// The fonts: looked at, installed and removed (#2445).
    Fonts,
    /// Which programs' notification-area icons show on the taskbar.
    Taskbar,
    /// The computer's accounts (an administrator's).
    Users,
    /// The screen resolution.
    Display,
    /// The volume, the computer's and each program's.
    Sound,
    /// Notices, do not disturb, and each sender's (#499).
    Notifications,
    /// Clipboard history (Win+V) and clearing it (#503).
    Clipboard,
    /// The launcher (Alt+Space): its shortcut, its web search, what it
    /// shows, what it learned (#589).
    Launcher,
    /// The clock, the time zone and how the time is written.
    DateTime,
    /// The keyboard layouts and how they switch (#505).
    Keyboard,
    /// The network card, its addresses, names and the proxy.
    Network,
    /// The Bluetooth adapter and its devices.
    Bluetooth,
    /// The programs installed, and which opens each kind of file.
    Apps,
    /// The firewall (an administrator's).
    Firewall,
    /// New versions of OTW's parts.
    Updates,
    /// Put this OTW on one of the computer's disks (#15).
    Install,
    /// OTW's version and the computer's parts.
    About,
}

/// The section an `ms-settings:` link's page names (`defaultapps`), and
/// whether it is Default apps (the Apps section's second tab); None: the
/// first section.
pub fn section_of_page(page: &str) -> (Option<Section>, bool) {
    let page = page.to_ascii_lowercase();
    let section = match page.as_str() {
        "defaultapps" | "startupapps" | "appsfeatures" | "appsfeatures-app" | "optionalfeatures" => Section::Apps,
        "display" | "screenrotation" => Section::Display,
        "sound" | "sound-devices" | "apps-volume" => Section::Sound,
        "notifications" | "quiethours" | "quietmomentshome" | "quietmomentsscheduled" | "quietmomentsgame" | "quietmomentspresentation" => Section::Notifications,
        "dateandtime" | "regionformatting" => Section::DateTime,
        "bluetooth" | "connecteddevices" => Section::Bluetooth,
        "about" => Section::About,
        "clipboard" => Section::Clipboard,
        "launcher" => Section::Launcher,
        "fonts" => Section::Fonts,
        "keyboard" | "regionlanguage" | "typing" | "keyboard-advanced" => Section::Keyboard,
        "taskbar" | "notifyicons" => Section::Taskbar,
        "windowsupdate" | "windowsupdate-action" => Section::Updates,
        "yourinfo" | "signinoptions" => Section::Account,
        "otherusers" | "family-group" => Section::Users,
        "windowsdefender" | "network-firewall" => Section::Firewall,
        page if page.starts_with("network") || page == "proxy" => Section::Network,
        page if page.starts_with("personalization") || page == "themes" || page == "colors" || page == "lockscreen" => Section::Personalise,
        _ => return (None, false),
    };
    (Some(section), page == "defaultapps")
}

/// The sections, in the order the list shows them.
pub const SECTIONS: &[Section] = &[Section::Account, Section::Personalise, Section::Fonts, Section::Taskbar, Section::Users, Section::Display, Section::Sound, Section::Notifications, Section::Clipboard, Section::Launcher, Section::DateTime, Section::Keyboard, Section::Network, Section::Bluetooth, Section::Apps, Section::Firewall, Section::Updates, Section::Install, Section::About];

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Self::Account => "Your account",
            Self::Personalise => "Personalisation",
            Self::Fonts => "Fonts",
            Self::Taskbar => "Taskbar",
            Self::Users => "User accounts",
            Self::Display => "Display",
            Self::Sound => "Sound",
            Self::Notifications => "Notifications",
            Self::Clipboard => "Clipboard",
            Self::Launcher => "Launcher",
            Self::DateTime => "Date and time",
            Self::Keyboard => "Keyboard",
            Self::Network => "Network",
            Self::Bluetooth => "Bluetooth & devices",
            Self::Apps => "Apps",
            Self::Firewall => "Firewall",
            Self::Updates => "Updates",
            Self::Install => "Install OTW",
            Self::About => "About",
        }
    }

    /// One line under the section's title.
    pub fn summary(self) -> &'static str {
        match self {
            Self::Account => "Who you are, and your password.",
            Self::Personalise => "The desktop's background.",
            Self::Fonts => "The fonts programs write with: look at them, add your own, remove them.",
            Self::Taskbar => "Which programs' icons show in the notification area.",
            Self::Users => "Add and remove users, change their passwords and account types.",
            Self::Display => "The screen's resolution.",
            Self::Sound => "The volume, the computer's and each program's.",
            Self::Notifications => "Notices from programs and OTW, and do not disturb.",
            Self::Clipboard => "Clipboard history (Win+V), and clearing what was copied.",
            Self::Launcher => "The keys that open it, its web search, what it shows, and what it learned.",
            Self::DateTime => "The clock, the time zone, and how the time is written.",
            Self::Keyboard => "Your keyboard layouts, and the keys that switch between them.",
            Self::Network => "The network card, its addresses, names and the proxy.",
            Self::Bluetooth => "The Bluetooth adapter, and the keyboards and mice paired with it.",
            Self::Apps => "Uninstall programs, and choose which program opens each kind of file.",
            Self::Firewall => "Which programs other computers can reach.",
            Self::Updates => "New versions of OTW and the App Center.",
            Self::Install => "Put this OTW on one of the computer's disks.",
            Self::About => "OTW's version and this computer's parts.",
        }
    }

    /// Its icon: its own symbol on a tile of its colour (#1822).
    pub fn icon(self) -> Art {
        use crate::shell::icons::Page;
        Art::Page(match self {
            Self::Account => Page::Account,
            Self::Personalise => Page::Personalise,
            Self::Fonts => Page::Fonts,
            Self::Taskbar => Page::Taskbar,
            Self::Users => Page::Users,
            Self::Display => Page::Display,
            Self::Sound => Page::Sound,
            Self::Notifications => Page::Notifications,
            Self::Clipboard => Page::Clipboard,
            Self::Launcher => Page::Launcher,
            Self::DateTime => Page::DateTime,
            Self::Keyboard => Page::Keyboard,
            Self::Network => Page::Network,
            Self::Bluetooth => Page::Bluetooth,
            Self::Apps => Page::Apps,
            Self::Firewall => Page::Firewall,
            Self::Updates => Page::Updates,
            Self::Install => Page::Install,
            Self::About => Page::About,
        })
    }

    /// Whether the section changes the computer for everyone, and so
    /// needs an administrator's rights.
    pub fn admin(self) -> bool {
        matches!(self, Self::Users | Self::Firewall)
    }

}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Close,
    Caption,
    Nav(Section),
    /// "Change settings" on an administrator's section not open yet.
    Unlock,
    /// The section's own page.
    Page,
}

pub struct Window {
    pub rect: Rect,
    /// The sections this computer has (no User accounts without accounts).
    pub sections: Vec<Section>,
    pub section: Section,
    /// The caption is being dragged, grabbed at this offset.
    pub drag: Option<(i32, i32)>,
    /// The User accounts page, once an administrator opened it.
    pub users: Option<users::Panel>,
    /// The Firewall page, once an administrator opened it.
    pub firewall: Option<firewall::Panel>,
    /// The Display page, made when shown.
    pub display: Option<display::Page>,
    /// The Your account page, made when shown.
    pub account: Option<account::Page>,
    /// The About page, made when shown.
    pub about: Option<about::Page>,
    /// The Updates page, made when shown.
    pub updates: Option<updates::Page>,
    /// The Personalisation page, made when shown.
    pub personalise: Option<personalise::Page>,
    /// The Fonts page, made when shown (#2445).
    pub fonts: Option<super::fonts_page::Page>,
    /// The Date and time page, made when shown.
    pub datetime: Option<datetime::Page>,
    /// The Network page, made when shown.
    pub network: Option<network::Page>,
    /// The Bluetooth & devices page, made when shown.
    pub bluetooth: Option<bluetooth::Page>,
    /// The Apps page, made when shown.
    pub apps: Option<apps::Page>,
    /// The Sound page, made when shown.
    pub sound: Option<sound::Page>,
    /// The Notifications page, made when shown.
    pub notifications: Option<super::notify_page::Page>,
    /// The Taskbar page, made when shown.
    pub taskbar: Option<taskbar::Page>,
    /// The Clipboard page, made when shown.
    pub clipboard: Option<super::clip_history::page::Page>,
    /// The Launcher page, made when shown (#589).
    pub launcher: Option<super::launcher::page::Page>,
    /// The Keyboard page, made when shown.
    pub keyboard: Option<super::keyboard_page::Page>,
    /// The Install OTW page, made when shown.
    pub install: Option<super::install_page::Page>,
    /// The scale it is drawn at (#1802): `rect` is on the screen, the rest
    /// (the caption, the list, the pages) is laid out at 100 % in
    /// [`Self::area`] and drawn through [`Self::zoom`].
    pub scale: Scale,
}

impl Window {
    pub fn new(sections: Vec<Section>, section: Section, screen: (i32, i32)) -> Self {
        let s = Scale::shell();
        let (w, h) = (s.px(WIDTH).min(screen.0), s.px(HEIGHT).min(screen.1 - taskbar_height()));
        let x = ((screen.0 - w) / 2).max(0);
        let y = ((screen.1 - taskbar_height() - h) / 2).max(0);
        let mut window = Self { rect: Rect::sized(x, y, w, h), sections, section, drag: None, users: None, firewall: None, display: None, account: None, about: None, updates: None, personalise: None, fonts: None, datetime: None, network: None, bluetooth: None, apps: None, sound: None, notifications: None, taskbar: None, clipboard: None, launcher: None, keyboard: None, install: None, scale: s };
        window.layout();
        window
    }

    /// The window as it is laid out, at 100 % (#1802): `rect` at 100 %.
    pub fn area(&self) -> Rect {
        self.scale.logical(self.rect)
    }

    /// What draws [`Self::area`] over `rect`; none at 100 %.
    pub fn zoom(&self) -> Zoom {
        self.scale.zoom(self.rect)
    }

    /// A point on the screen in the window's 100 % layout.
    pub fn point(&self, x: i32, y: i32) -> (i32, i32) {
        self.zoom().unmap((x, y))
    }

    /// Where a part of the 100 % layout is on the screen.
    pub fn on_screen(&self, rect: Rect) -> Rect {
        self.zoom().rect(rect)
    }

    /// The smallest it gets when resized, on the screen.
    pub fn min_size() -> (i32, i32) {
        let s = Scale::shell();
        (s.px(MIN_SIZE.0), s.px(MIN_SIZE.1))
    }

    /// The shell's scale changed: the window grows or shrinks with it and
    /// stays on the screen.
    pub fn rescale(&mut self, screen: (i32, i32)) {
        let s = Scale::shell();
        if s == self.scale {
            return;
        }
        let (w, h) = (s.px(self.scale.unpx(self.rect.width())), s.px(self.scale.unpx(self.rect.height())));
        self.rect = Rect::sized(self.rect.left, self.rect.top, w, h);
        self.fit_screen(screen);
    }

    /// The section `step` places from the one shown (wrapping round).
    pub fn step(&self, step: i32) -> Section {
        let count = self.sections.len().max(1) as i32;
        let at = self.sections.iter().position(|&s| s == self.section).unwrap_or(0) as i32;
        self.sections.get((at + step).rem_euclid(count) as usize).copied().unwrap_or(self.section)
    }

    // ── Layout ───────────────────────────────────────────────────────────

    pub fn caption_rect(&self) -> Rect {
        let r = self.area();
        Rect::new(r.left + 3, r.top + 3, r.right - 3, r.top + 3 + CAPTION)
    }

    pub fn close_rect(&self) -> Rect {
        let r = self.area();
        Rect::sized(r.right - 3 - CAPTION_BUTTON, r.top + 3, CAPTION_BUTTON, CAPTION)
    }

    /// The list of sections.
    pub fn nav_rect(&self) -> Rect {
        let r = self.area();
        Rect::new(r.left + 3, r.top + 3 + CAPTION, r.left + 3 + NAV, r.bottom - 3)
    }

    /// How far apart the list's rows are: [`NAV_ROW`], or less when the
    /// window is too short for every section (#598: at [`MIN_SIZE`] the
    /// last of 13 rows ran past the bottom border, and a click there
    /// missed), down to [`NAV_ROW_MIN`].
    fn nav_pitch(&self) -> i32 {
        let count = self.sections.len().max(1) as i32;
        let room = self.nav_rect().height() - 2 * NAV_PAD;
        (room / count).clamp(NAV_ROW_MIN, NAV_ROW)
    }

    /// Section `section`'s row in the list (when the list has it).
    pub fn nav_row(&self, section: Section) -> Option<Rect> {
        let index = self.sections.iter().position(|&s| s == section)?;
        let nav = self.nav_rect();
        let pitch = self.nav_pitch();
        let top = nav.top + NAV_PAD + index as i32 * pitch;
        Some(Rect::new(nav.left + 8, top, nav.right - 8, top + pitch - 2))
    }

    /// Where the chosen section's page is.
    pub fn content_rect(&self) -> Rect {
        let r = self.area();
        Rect::new(r.left + 3 + NAV, r.top + 3 + CAPTION, r.right - 3, r.bottom - 3)
    }

    /// "Change settings" on an administrator's page not open yet.
    pub fn unlock_rect(&self) -> Rect {
        let c = self.content_rect();
        Rect::sized(c.left + 18, c.top + 14 + 70, 150, BUTTON_H)
    }

    /// Whether the section shown needs an administrator and has not got
    /// one yet.
    /// The text box of the page shown that has the keyboard, and where it
    /// is (#628, #629).
    pub fn text_box(&self) -> Option<(&Edit, Rect)> {
        if self.locked() {
            return None;
        }
        match self.section {
            Section::Users => self.users.as_ref()?.text_box(),
            Section::Firewall => self.firewall.as_ref()?.text_box(),
            Section::Account => self.account.as_ref()?.text_box(),
            Section::DateTime => self.datetime.as_ref()?.text_box(),
            Section::Network => self.network.as_ref()?.text_box(),
            Section::Apps => self.apps.as_ref()?.text_box(),
            Section::Launcher => self.launcher.as_ref()?.text_box(),
            Section::Fonts => self.fonts.as_ref()?.text_box(),
            Section::Updates => self.updates.as_ref()?.text_box(),
            Section::Install => self.install.as_ref()?.text_box(),
            _ => None,
        }
    }

    pub fn text_box_mut(&mut self) -> Option<&mut Edit> {
        if self.locked() {
            return None;
        }
        match self.section {
            Section::Users => self.users.as_mut()?.text_box_mut(),
            Section::Firewall => self.firewall.as_mut()?.text_box_mut(),
            Section::Account => self.account.as_mut()?.text_box_mut(),
            Section::DateTime => self.datetime.as_mut()?.text_box_mut(),
            Section::Network => self.network.as_mut()?.text_box_mut(),
            Section::Apps => self.apps.as_mut()?.text_box_mut(),
            Section::Launcher => self.launcher.as_mut()?.text_box_mut(),
            Section::Fonts => self.fonts.as_mut()?.text_box_mut(),
            Section::Updates => self.updates.as_mut()?.text_box_mut(),
            Section::Install => self.install.as_mut()?.text_box_mut(),
            _ => None,
        }
    }

    pub fn locked(&self) -> bool {
        match self.section {
            Section::Users => self.users.is_none(),
            Section::Firewall => self.firewall.is_none(),
            Section::Display | Section::Sound | Section::Notifications | Section::Clipboard | Section::Launcher | Section::Keyboard | Section::DateTime | Section::Network | Section::Bluetooth | Section::Apps | Section::Account | Section::Personalise | Section::Fonts | Section::Updates | Section::Install | Section::About | Section::Taskbar => false,
        }
    }

    /// Put the pages where the window is (after it moved).
    pub fn layout(&mut self) {
        self.scale = Scale::shell();
        let content = self.content_rect();
        if let Some(panel) = &mut self.users {
            panel.embed(content);
        }
        if let Some(panel) = &mut self.firewall {
            panel.embed(content);
        }
        if let Some(page) = &mut self.display {
            page.rect = content;
        }
        if let Some(page) = &mut self.account {
            page.rect = content;
        }
        if let Some(page) = &mut self.about {
            page.rect = content;
            page.scroll = page.scroll.min(page.max_scroll());
        }
        if let Some(page) = &mut self.updates {
            page.rect = content;
        }
        if let Some(page) = &mut self.personalise {
            page.rect = content;
        }
        if let Some(page) = &mut self.fonts {
            page.rect = content;
        }
        if let Some(page) = &mut self.datetime {
            page.rect = content;
        }
        if let Some(page) = &mut self.network {
            page.rect = content;
        }
        if let Some(page) = &mut self.apps {
            page.rect = content;
        }
        if let Some(page) = &mut self.bluetooth {
            page.rect = content;
        }
        if let Some(page) = &mut self.sound {
            page.rect = content;
        }
        if let Some(page) = &mut self.notifications {
            page.rect = content;
        }
        if let Some(page) = &mut self.taskbar {
            page.rect = content;
        }
        if let Some(page) = &mut self.clipboard {
            page.rect = content;
        }
        if let Some(page) = &mut self.launcher {
            page.rect = content;
        }
        if let Some(page) = &mut self.keyboard {
            page.rect = content;
        }
        if let Some(page) = &mut self.install {
            page.rect = content;
        }
    }

    /// What is at (x, y) on the screen.
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if !self.rect.contains(x, y) {
            return None;
        }
        let (x, y) = self.point(x, y);
        if self.close_rect().contains(x, y) {
            return Some(Hit::Close);
        }
        if self.caption_rect().contains(x, y) {
            return Some(Hit::Caption);
        }
        if let Some(&section) = self.sections.iter().find(|&&s| self.nav_row(s).is_some_and(|r| r.contains(x, y))) {
            return Some(Hit::Nav(section));
        }
        if self.content_rect().contains(x, y) {
            if self.locked() && self.unlock_rect().contains(x, y) {
                return Some(Hit::Unlock);
            }
            return Some(Hit::Page);
        }
        None
    }

    /// Move the window (its caption dragged) on a screen of `screen`.
    pub fn drag_to(&mut self, x: i32, y: i32, screen: (i32, i32)) -> bool {
        let Some((grab_x, grab_y)) = self.drag else {
            return false;
        };
        let (w, h) = (self.rect.width(), self.rect.height());
        let left = (x - grab_x).clamp(-w + 40, screen.0 - 40);
        let top = (y - grab_y).clamp(0, (screen.1 - taskbar_height() - self.scale.px(CAPTION)).max(0));
        self.rect = Rect::sized(left, top, w, h);
        self.layout();
        true
    }

    /// Resized (by a border): the pages follow.
    pub fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
        self.layout();
    }

    /// The screen changed size: the window stays on it, made smaller if
    /// it no longer fits.
    pub fn fit_screen(&mut self, screen: (i32, i32)) {
        let (w, h) = (self.rect.width().min(screen.0), self.rect.height().min(screen.1 - taskbar_height()));
        let x = self.rect.left.clamp(0, (screen.0 - w).max(0));
        let y = self.rect.top.clamp(0, (screen.1 - taskbar_height() - h).max(0));
        self.rect = Rect::sized(x, y, w, h);
        self.layout();
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        p.zoomed(self.zoom(), |p| self.paint_zoomed(p));
    }

    /// Drawn as laid out, at 100 % ([`Self::area`]).
    fn paint_zoomed(&self, p: &mut Painter<'_>) {
        Shell::paint_frame(p, self.area(), self.caption_rect(), "Settings", Some(Art::Settings), true, &[(self.close_rect(), theme::GLYPH_CLOSE)]);
        let nav = self.nav_rect();
        p.fill(nav, theme::well());
        for &section in &self.sections {
            let Some(row) = self.nav_row(section) else {
                continue;
            };
            if section == self.section {
                theme::rounded(p, row, 4, theme::selection());
            }
            icons::show(p, section.icon(), row.left + 8, row.top + (row.height() - 16) / 2, 16);
            p.utext(row.left + 32, row.top + (row.height() - 13) / 2, section.title(), theme::text(), section == self.section);
        }
        match self.section {
            Section::Users if self.users.is_some() => self.users.as_ref().expect("open").paint(p),
            Section::Firewall if self.firewall.is_some() => self.firewall.as_ref().expect("open").paint(p),
            Section::Display if self.display.is_some() => self.display.as_ref().expect("made").paint(p),
            Section::Account if self.account.is_some() => self.account.as_ref().expect("made").paint(p),
            Section::About if self.about.is_some() => self.about.as_ref().expect("made").paint(p),
            Section::Personalise if self.personalise.is_some() => self.personalise.as_ref().expect("made").paint(p),
            Section::Updates if self.updates.is_some() => self.updates.as_ref().expect("made").paint(p),
            Section::DateTime if self.datetime.is_some() => self.datetime.as_ref().expect("made").paint(p),
            Section::Network if self.network.is_some() => self.network.as_ref().expect("made").paint(p),
            Section::Bluetooth if self.bluetooth.is_some() => self.bluetooth.as_ref().expect("made").paint(p),
            Section::Apps if self.apps.is_some() => self.apps.as_ref().expect("made").paint(p),
            Section::Sound if self.sound.is_some() => self.sound.as_ref().expect("made").paint(p),
            Section::Notifications if self.notifications.is_some() => self.notifications.as_ref().expect("made").paint(p),
            Section::Taskbar if self.taskbar.is_some() => self.taskbar.as_ref().expect("made").paint(p),
            Section::Clipboard if self.clipboard.is_some() => self.clipboard.as_ref().expect("made").paint(p),
            Section::Launcher if self.launcher.is_some() => self.launcher.as_ref().expect("made").paint(p),
            Section::Fonts if self.fonts.is_some() => self.fonts.as_ref().expect("made").paint(p),
            Section::Keyboard if self.keyboard.is_some() => self.keyboard.as_ref().expect("made").paint(p),
            Section::Install if self.install.is_some() => self.install.as_ref().expect("made").paint(p),
            section => self.paint_locked(p, section),
        }
    }

    /// An administrator's section before an administrator opened it.
    fn paint_locked(&self, p: &mut Painter<'_>, section: Section) {
        let c = self.content_rect();
        p.fill(c, theme::surface());
        let (left, top) = (c.left + 18, c.top + 14);
        p.utext(left, top, section.title(), theme::text(), true);
        p.utext(left, top + 18, &fit(section.summary(), c.right - 18 - left), theme::text_dim(), false);
        p.utext(left, top + 44, "Changing these settings needs an administrator's permission.", theme::text(), false);
        let button = self.unlock_rect();
        theme::rounded(p, button, 4, theme::accent_strong());
        icons::show(p, Art::Shield, button.left + 8, button.top + (button.height() - 16) / 2, 16);
        let label = "Change settings";
        p.utext(button.left + 30 + (button.width() - 30 - 8 - glyphs::width(label)) / 2, button.top + (button.height() - 13) / 2, label, 0xFFFFFF, false);
    }
}

// ── The shell's side ─────────────────────────────────────────────────────

impl Shell {
    /// The Settings window, when open.
    pub fn settings(&self) -> Option<&Window> {
        self.settings.as_ref()
    }

    /// The sections of this computer's Settings: User accounts only where
    /// there are accounts.
    pub(super) fn settings_sections(&self) -> Vec<Section> {
        SECTIONS
            .iter()
            .copied()
            .filter(|&s| match s {
                Section::Users => self.accounts.is_some(),
                Section::Account => self.accounts.is_some() && self.user.is_some(),
                _ => true,
            })
            .collect()
    }

    /// Open the Settings window (or bring it back) on `section`.
    pub fn open_settings(&mut self, section: Section) {
        self.show_section(section, false);
    }

    /// Open the Settings window on its first section.
    pub fn open_settings_home(&mut self) {
        let first = self.settings_sections()[0];
        self.open_settings(first);
    }

    /// Show `section` in the Settings window, opening the window first if
    /// need be. An administrator's section opens at once when the shell
    /// has the rights already; otherwise `ask` asks for them (User Account
    /// Control) and the page waits, locked, until they are given.
    pub(super) fn show_section(&mut self, section: Section, ask: bool) {
        if self.settings.is_none() {
            self.settings = Some(Window::new(self.settings_sections(), section, self.screen));
        }
        self.commit_rename();
        self.menu = None;
        self.focus_settings();
        let window = self.settings.as_mut().expect("open");
        window.section = section;
        if section == Section::Display {
            return self.show_display();
        }
        if section == Section::Account {
            return self.show_account();
        }
        if section == Section::About {
            return self.show_about();
        }
        if section == Section::Personalise {
            return self.show_personalise();
        }
        if section == Section::Updates {
            return self.refresh_updates_page();
        }
        if section == Section::DateTime {
            return self.show_datetime();
        }
        if section == Section::Network {
            return self.show_network();
        }
        if section == Section::Apps {
            return self.show_apps();
        }
        if section == Section::Bluetooth {
            return self.show_bluetooth();
        }
        if section == Section::Sound {
            return self.show_sound();
        }
        if section == Section::Notifications {
            return self.show_notifications();
        }
        if section == Section::Taskbar {
            return self.show_taskbar();
        }
        if section == Section::Clipboard {
            return self.show_clip_page();
        }
        if section == Section::Launcher {
            return self.show_launcher_page();
        }
        if section == Section::Fonts {
            return self.show_fonts();
        }
        if section == Section::Install {
            return self.show_install();
        }
        if section == Section::Keyboard {
            return self.show_keyboard_page();
        }
        if !window.locked() {
            return;
        }
        let token = self.acting_token();
        let (pending, app_name, app_path) = match section {
            Section::Users => {
                if self.accounts.is_none() {
                    return;
                }
                (Pending::Users, "User Accounts", "OTW User Accounts")
            }
            Section::Firewall => (Pending::Firewall, "Firewall settings", "OTW Firewall"),
            Section::Display | Section::Sound | Section::Notifications | Section::Clipboard | Section::Launcher | Section::Keyboard | Section::DateTime | Section::Network | Section::Bluetooth | Section::Apps | Section::Account | Section::Personalise | Section::Fonts | Section::Updates | Section::Install | Section::About | Section::Taskbar => return,
        };
        if ask || token.elevated || token.is_legacy() {
            self.elevate_then(pending, app_name, app_path);
        }
    }

    /// The Settings window, made if need be (an administrator's page
    /// arrives after the window was closed).
    pub(super) fn settings_window(&mut self, section: Section) -> &mut Window {
        if self.settings.is_none() {
            self.settings = Some(Window::new(self.settings_sections(), section, self.screen));
        }
        let window = self.settings.as_mut().expect("open");
        window.section = section;
        window
    }

    /// Close the window. A resolution not yet kept goes back, as if the
    /// question had been answered Revert.
    pub(super) fn close_settings(&mut self) {
        if let Some(confirm) = self.display_page().and_then(|page| page.confirm.take()) {
            let _ = adapter::change(confirm.previous, false);
        }
        self.settings = None;
        if self.focus == Focus::Settings {
            self.leave_shell_window();
        }
    }

    /// A press in the Settings window.
    pub(super) fn settings_down(&mut self, x: i32, y: i32, button: Button) {
        if button != Button::Left {
            return;
        }
        let Some(window) = &mut self.settings else {
            return;
        };
        let hit = window.hit(x, y);
        let grab = (x - window.rect.left, y - window.rect.top);
        // The pages are laid out at 100 % (#1802).
        let (x, y) = window.point(x, y);
        match hit {
            None => {}
            Some(Hit::Close) => self.close_settings(),
            Some(Hit::Caption) => window.drag = Some(grab),
            Some(Hit::Nav(section)) => self.show_section(section, false),
            Some(Hit::Unlock) => {
                let section = window.section;
                self.show_section(section, true);
            }
            Some(Hit::Page) => match window.section {
                Section::Users => {
                    if let Some(outcome) = window.users.as_mut().map(|panel| panel.click(x, y)) {
                        self.users_outcome(outcome);
                    }
                }
                Section::Firewall => {
                    if let Some(outcome) = window.firewall.as_mut().map(|panel| panel.click(x, y, self.volume.as_ref())) {
                        self.firewall_outcome(outcome);
                    }
                }
                Section::Display => {
                    if let Some(outcome) = window.display.as_mut().map(|page| page.click(x, y)) {
                        self.display_outcome(outcome);
                    }
                }
                Section::Account => {
                    if let Some(outcome) = window.account.as_mut().map(|page| page.click(x, y)) {
                        self.account_outcome(outcome);
                    }
                }
                Section::Updates => {
                    if let Some(outcome) = window.updates.as_mut().map(|page| page.click(x, y)) {
                        self.updates_outcome(outcome);
                    }
                }
                Section::Personalise => {
                    if let Some(outcome) = window.personalise.as_mut().map(|page| page.click(x, y)) {
                        self.personalise_outcome(outcome);
                    }
                }
                Section::DateTime => {
                    if let Some(outcome) = window.datetime.as_mut().map(|page| page.click(x, y)) {
                        self.datetime_outcome(outcome);
                    }
                }
                Section::Network => {
                    if let Some(outcome) = window.network.as_mut().map(|page| page.click(x, y)) {
                        self.network_outcome(outcome);
                    }
                }
                Section::Apps => {
                    if let Some(outcome) = window.apps.as_mut().map(|page| page.click(x, y)) {
                        self.apps_outcome(outcome);
                    }
                }
                Section::Bluetooth => {
                    if let Some(outcome) = window.bluetooth.as_mut().map(|page| page.click(x, y)) {
                        self.bluetooth_outcome(outcome);
                    }
                }
                Section::Sound => {
                    if let Some(page) = window.sound.as_mut() {
                        page.click(x, y);
                    }
                }
                Section::Notifications => {
                    if let Some(outcome) = window.notifications.as_mut().map(|page| page.click(x, y)) {
                        self.notifications_outcome(outcome);
                    }
                }
                Section::Taskbar => {
                    if let Some(outcome) = window.taskbar.as_mut().map(|page| page.click(x, y)) {
                        self.taskbar_outcome(outcome);
                    }
                }
                Section::Clipboard => {
                    if let Some(outcome) = window.clipboard.as_mut().map(|page| page.click(x, y)) {
                        self.clip_page_outcome(outcome);
                    }
                }
                Section::Launcher => {
                    if let Some(outcome) = window.launcher.as_mut().map(|page| page.click(x, y)) {
                        self.launcher_page_outcome(outcome);
                    }
                }
                Section::Fonts => {
                    if let Some(outcome) = window.fonts.as_mut().map(|page| page.click(x, y)) {
                        self.fonts_outcome(outcome);
                    }
                }
                Section::Keyboard => {
                    if let Some(outcome) = window.keyboard.as_mut().map(|page| page.click(x, y)) {
                        self.keyboard_page_outcome(outcome);
                    }
                }
                Section::Install => self.install_click(x, y),
                Section::About => {
                    // Its scroll bar (#1843); its Get started row (#2439)
                    // and its Components row (#3051).
                    let row = window.about.as_mut().and_then(|page| if page.click(x, y) { None } else { page.row_at(x, y).map(|row| page.rows[row].0.clone()) });
                    match row.as_deref() {
                        Some(super::get_started::window::TITLE) => self.open_get_started(),
                        Some(super::get_started::components::page::ROW_TITLE) => self.open_components(),
                        _ => {}
                    }
                }
            },
        }
    }

    /// A key for the Settings window. Ctrl+Tab and Ctrl+Shift+Tab go
    /// through the sections; Alt+F4 closes it; the rest is the page's.
    pub(super) fn settings_key(&mut self, key: Key, mods: Mods) {
        let Some(window) = &mut self.settings else {
            return;
        };
        if key == Key::Tab && mods.ctrl {
            let next = window.step(if mods.shift { -1 } else { 1 });
            return self.show_section(next, false);
        }
        if key == Key::F4 && mods.alt {
            return self.close_settings();
        }
        if window.locked() {
            match key {
                Key::Up | Key::Down => {
                    let next = window.step(if key == Key::Up { -1 } else { 1 });
                    self.show_section(next, false);
                }
                Key::Enter => {
                    let section = window.section;
                    self.show_section(section, true);
                }
                Key::Escape => self.close_settings(),
                _ => {}
            }
            return;
        }
        match window.section {
            Section::Users => {
                let outcome = window.users.as_mut().expect("open").key(key, mods);
                self.users_outcome(outcome);
            }
            Section::Firewall => {
                let volume = self.volume.clone();
                let outcome = window.firewall.as_mut().expect("open").key(key, mods, volume.as_ref());
                self.firewall_outcome(outcome);
            }
            Section::Display => {
                if let Some(outcome) = window.display.as_mut().map(|page| page.key(key, mods)) {
                    self.display_outcome(outcome);
                }
            }
            Section::Updates => {
                // The page first (Tab, its buttons, the Add form's fields).
                let outcome = window.updates.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(super::update_repos::Outcome::Nothing) | None => match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    },
                    Some(outcome) => self.updates_outcome(outcome),
                }
            }
            // The page first; Escape and the arrows it leaves are the
            // window's.
            Section::Install => {
                if !self.install_key(key, mods) {
                    match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = self.settings.as_ref().expect("open").step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    }
                }
            }
            // The page scrolls first (#1843): Up and Down go on to the
            // next section at its top and bottom.
            Section::About if window.about.as_mut().is_some_and(|page| page.key(key)) => {}
            Section::About => match key {
                Key::Escape => self.close_settings(),
                Key::Up | Key::Down => {
                    let next = window.step(if key == Key::Up { -1 } else { 1 });
                    self.show_section(next, false);
                }
                _ => {}
            },
            Section::Personalise => {
                let outcome = window.personalise.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(personalise::Outcome::Nothing) | None => match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    },
                    Some(outcome) => self.personalise_outcome(outcome),
                }
            }
            Section::DateTime => {
                let outcome = window.datetime.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(datetime::Outcome::Nothing) | None => match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    },
                    Some(outcome) => self.datetime_outcome(outcome),
                }
            }
            Section::Network => {
                let outcome = window.network.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(network::Outcome::Nothing) | None => match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    },
                    Some(outcome) => self.network_outcome(outcome),
                }
            }
            Section::Apps => {
                let outcome = window.apps.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(apps::Outcome::Nothing) | None => match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    },
                    Some(outcome) => self.apps_outcome(outcome),
                }
            }
            Section::Bluetooth => {
                let outcome = window.bluetooth.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(bluetooth::Outcome::Nothing) | None => match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    },
                    Some(outcome) => self.bluetooth_outcome(outcome),
                }
            }
            Section::Sound => {
                let outcome = window.sound.as_mut().map(|page| page.key(key, mods));
                if let Some(sound::Outcome::Nothing) | None = outcome {
                    match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    }
                }
            }
            Section::Notifications => {
                let outcome = window.notifications.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(notify_page::Outcome::Nothing) | None => {
                        if let Key::Up | Key::Down = key {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                    }
                    Some(outcome) => self.notifications_outcome(outcome),
                }
            }
            Section::Taskbar => {
                let outcome = window.taskbar.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(taskbar::Outcome::Nothing) | None => match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    },
                    Some(outcome) => self.taskbar_outcome(outcome),
                }
            }
            Section::Clipboard => {
                let outcome = window.clipboard.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(super::clip_history::page::Outcome::Nothing) | None => match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    },
                    Some(outcome) => self.clip_page_outcome(outcome),
                }
            }
            Section::Launcher => {
                let outcome = window.launcher.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(super::launcher::page::Outcome::Nothing) | None => match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    },
                    Some(outcome) => self.launcher_page_outcome(outcome),
                }
            }
            Section::Fonts => {
                let outcome = window.fonts.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(super::fonts_page::Outcome::Nothing) | None => match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    },
                    Some(outcome) => self.fonts_outcome(outcome),
                }
            }
            Section::Keyboard => {
                let outcome = window.keyboard.as_mut().map(|page| page.key(key, mods));
                match outcome {
                    Some(super::keyboard_page::Outcome::Nothing) | None => match key {
                        Key::Escape => self.close_settings(),
                        Key::Up | Key::Down => {
                            let next = window.step(if key == Key::Up { -1 } else { 1 });
                            self.show_section(next, false);
                        }
                        _ => {}
                    },
                    Some(outcome) => self.keyboard_page_outcome(outcome),
                }
            }
            Section::Account => {
                if key == Key::Escape {
                    return self.close_settings();
                }
                if let Some(outcome) = window.account.as_mut().map(|page| page.key(key, mods)) {
                    self.account_outcome(outcome);
                }
            }
        }
    }

    // ── About ────────────────────────────────────────────────────────────

    /// Tell the About page what the computer has (the host's description,
    /// asked each time the page is shown).
    pub fn set_facts(&mut self, facts: about::Facts) {
        self.facts = Some(facts);
    }

    /// The About page: the host's description, then the screen and who
    /// is logged on.
    fn show_about(&mut self) {
        let mut rows = self.facts.as_ref().map(|facts| facts()).unwrap_or_default();
        let screen = self.screen;
        let mode = adapter::current(screen);
        let screen_text = match adapter::name() {
            Some(name) => format!("{} ({name})", mode.label()),
            None => mode.label(),
        };
        rows.push(("Screen".into(), screen_text));
        if let Some(user) = &self.user {
            let kind = if user.user.admin { "administrator" } else { "standard user" };
            rows.push(("Logged on".into(), format!("{} ({kind})", user.user.name)));
        }
        rows.extend(self.app_center_installed().then(|| (super::get_started::window::TITLE.into(), "Install the usual programs: press here".into())));
        rows.extend(self.app_center_installed().then(|| (super::get_started::components::page::ROW_TITLE.into(), "Install what many programs need: press here".into())));
        let window = self.settings.as_mut().expect("open");
        window.about = Some(about::Page::new(window.content_rect(), rows));
    }

    // ── Your account ─────────────────────────────────────────────────────

    /// The Your account page, for whoever is logged on.
    fn show_account(&mut self) {
        let Some(user) = self.user.as_ref().map(|t| (t.user.name.clone(), t.user.admin)) else {
            return;
        };
        let window = self.settings.as_mut().expect("open");
        if window.account.as_ref().is_none_or(|page| !page.name.eq_ignore_ascii_case(&user.0)) {
            window.account = Some(account::Page::new(window.content_rect(), &user.0, user.1));
        }
    }

    /// Change password on the Your account page: checked against the
    /// account store (the current password first), then saved.
    pub(super) fn account_outcome(&mut self, outcome: account::Outcome) {
        let account::Outcome::ChangePassword { old, new } = outcome else {
            return;
        };
        let (Some(store), Some(name)) = (&self.accounts, self.user.as_ref().map(|t| t.user.name.clone())) else {
            return;
        };
        let mut accounts = store.load();
        let salt = store.salt();
        let result = account::change_own_password(&mut accounts, &name, &old, &new, &salt).and_then(|()| store.save(&accounts));
        if let Some(page) = self.settings.as_mut().and_then(|w| w.account.as_mut()) {
            page.finish(result);
        }
    }

    // ── Display ──────────────────────────────────────────────────────────

    /// The Display page, with the adapter as it is now.
    fn show_display(&mut self) {
        let screen = self.screen;
        let (modes, current, saved, takes) = (adapter::modes(screen), adapter::current(screen), adapter::saved(), adapter::takes());
        let name = adapter::name().unwrap_or_else(|| "The desktop window".into());
        let (night, sun) = (self.night_settings(), self.sun_words());
        let scales = self.scale_choices(current);
        let window = self.settings.as_mut().expect("open");
        match &mut window.display {
            Some(page) if page.confirm.is_some() => {}
            Some(page) => page.replace(modes, current, saved),
            None => {
                let mut page = display::Page::new(window.content_rect(), name, modes, current, saved, takes);
                if !adapter::installed() {
                    page.message = Some("The resolution is the size of OTW's window: resize the window to change it.".into());
                }
                window.display = Some(page);
            }
        }
        if let Some(page) = &mut window.display {
            page.night = night;
            page.sun = sun;
            (page.scales, page.scale, page.recommended) = scales;
        }
    }

    /// The Display page's scales (#23): those the screen in `mode` offers,
    /// the user's (else the recommended one) and the recommended one.
    fn scale_choices(&self, mode: adapter::Mode) -> (Vec<u32>, u32, u32) {
        use crate::win32::dpi;
        let recommended = dpi::recommended_scale();
        let chosen = self.chosen_dpi().map_or(recommended, dpi::percent_of);
        let mut offered = dpi::offered((mode.width, mode.height));
        for scale in [recommended, chosen] {
            if !offered.contains(&scale) {
                offered.push(scale);
            }
        }
        offered.sort_unstable();
        (offered, chosen, recommended)
    }

    /// The scale chosen on the Display page: the user's `LogPixels` (none
    /// for the recommended one, which then follows the screen). The shell
    /// takes it at once, programs at the next log-on.
    fn set_scale(&mut self, percent: u32) {
        use crate::win32::{dpi, registry};
        let key = format!("{}\\Control Panel\\Desktop", self.user_key());
        if percent == dpi::recommended_scale() {
            registry::delete_value(&key, "LogPixels");
        } else {
            registry::set(&key, "LogPixels", 4, &dpi::dpi_of(percent).to_le_bytes());
        }
        // The taskbar at once (#23).
        dpi::set_shell_dpi(dpi::user_dpi(self.chosen_dpi()));
        // This window too (#1802).
        let screen = self.screen;
        if let Some(window) = self.settings.as_mut() {
            window.rescale(screen);
        }
        let current = adapter::current(self.screen);
        let scales = self.scale_choices(current);
        if let Some(page) = self.display_page() {
            (page.scales, page.scale, page.recommended) = scales;
            page.message = Some(format!("The scale is {percent} %. Programs take it when you next sign in."));
        }
        self.refresh();
    }

    pub(super) fn display_page(&mut self) -> Option<&mut display::Page> {
        self.settings.as_mut()?.display.as_mut()
    }

    /// The page's state after a change.
    fn refresh_display(&mut self, message: Option<String>) {
        let screen = self.screen;
        let (modes, current, saved) = (adapter::modes(screen), adapter::current(screen), adapter::saved());
        if let Some(page) = self.display_page() {
            page.replace(modes, current, saved);
            page.message = message;
        }
    }

    /// What the Display page asked for.
    pub(super) fn display_outcome(&mut self, outcome: display::Outcome) {
        match outcome {
            display::Outcome::Nothing | display::Outcome::Redraw => {}
            display::Outcome::Apply(mode) => {
                let previous = adapter::current(self.screen);
                let result = adapter::change(mode, false);
                let message = match result {
                    adapter::Changed::Now => {
                        self.refresh_display(None);
                        if let Some(page) = self.display_page() {
                            page.shown(previous, crate::shell::now());
                        }
                        return;
                    }
                    adapter::Changed::NextStart => format!("OTW starts at {} next time.", mode.label()),
                    adapter::Changed::Same => format!("OTW starts at {} next time, as now.", mode.label()),
                    adapter::Changed::BadMode => format!("The display cannot show {}.", mode.label()),
                    adapter::Changed::Failed(why) => why,
                };
                self.refresh_display(Some(message));
            }
            display::Outcome::Scale(percent) => self.set_scale(percent),
            display::Outcome::Night(settings) => {
                self.set_night(settings);
                if let Some(page) = self.display_page() {
                    page.night = settings;
                }
            }
            display::Outcome::Keep => {
                let current = adapter::current(self.screen);
                let message = match adapter::change(current, true) {
                    adapter::Changed::Failed(why) => Some(why),
                    _ => None,
                };
                self.refresh_display(message);
            }
            display::Outcome::Revert(previous) => {
                let message = match adapter::change(previous, false) {
                    adapter::Changed::Failed(why) => why,
                    _ => format!("The resolution went back to {}.", previous.label()),
                };
                self.refresh_display(Some(message));
            }
        }
    }

    /// Time passed: the Display page's question counts down. Returns
    /// whether the window needs painting again.
    pub(super) fn tick_settings(&mut self) -> bool {
        let clock = self.tick_datetime() | self.tick_network() | self.tick_bluetooth() | self.tick_apps() | self.tick_install() | self.tick_default_apps();
        let Some(outcome) = self.display_page().map(|page| page.tick(crate::shell::now())) else {
            return clock;
        };
        let redraw = outcome != display::Outcome::Nothing;
        self.display_outcome(outcome);
        redraw || clock
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::firewall::Policy;

    fn center(rect: Rect) -> (i32, i32) {
        (rect.left + rect.width() / 2, rect.top + rect.height() / 2)
    }

    #[test]
    fn the_window_is_centred_and_fits_small_screens() {
        let window = Window::new(SECTIONS.to_vec(), Section::Firewall, (1024, 768));
        assert_eq!(window.rect.width(), WIDTH);
        assert_eq!(window.rect.left, (1024 - WIDTH) / 2);
        let small = Window::new(SECTIONS.to_vec(), Section::Firewall, (640, 480));
        assert!(small.rect.right <= 640 && small.rect.bottom <= 480 - taskbar_height());
        // The list and the page share the inside, side by side.
        assert_eq!(window.nav_rect().right, window.content_rect().left);
        assert_eq!(window.content_rect().right, window.rect.right - 3);
    }

    #[test]
    fn the_list_names_each_section_once_and_hits_find_them() {
        let window = Window::new(SECTIONS.to_vec(), Section::Users, (1024, 768));
        for &section in SECTIONS {
            let (x, y) = center(window.nav_row(section).unwrap());
            assert_eq!(window.hit(x, y), Some(Hit::Nav(section)));
        }
        let (x, y) = center(window.close_rect());
        assert_eq!(window.hit(x, y), Some(Hit::Close));
        let (x, y) = center(window.caption_rect());
        assert_eq!(window.hit(x, y), Some(Hit::Caption));
        assert_eq!(window.hit(window.rect.right + 5, window.rect.top + 5), None);
    }

    #[test]
    fn every_section_is_in_the_list_at_the_smallest_size() {
        // #598: at MIN_SIZE the last row (About) ran past the bottom
        // border and a click on it missed. Rows get shorter instead, at
        // the smallest size and on a 640x480 screen; a window tall enough
        // for all of them keeps their height (18 sections since #15 are
        // a little more than the window's first size holds).
        let full = Window::new(SECTIONS.to_vec(), Section::About, (1024, 768));
        let mut tall = Window::new(SECTIONS.to_vec(), Section::About, (1024, 768));
        tall.set_rect(Rect::sized(40, 20, WIDTH, 700));
        let row = tall.nav_row(Section::About).unwrap();
        assert_eq!(row.height(), NAV_ROW - 2);
        let mut smallest = Window::new(SECTIONS.to_vec(), Section::About, (1024, 768));
        smallest.set_rect(Rect::sized(100, 100, MIN_SIZE.0, MIN_SIZE.1));
        let small_screen = Window::new(SECTIONS.to_vec(), Section::About, (640, 480));
        for window in [&full, &tall, &smallest, &small_screen] {
            let nav = window.nav_rect();
            let mut last_bottom = nav.top;
            for &section in SECTIONS {
                let r = window.nav_row(section).unwrap();
                assert!(r.top >= last_bottom && r.bottom <= nav.bottom - 4 && r.left >= nav.left && r.right <= nav.right, "{section:?} {r:?} in {nav:?}");
                assert!(r.height() >= 16, "room for its icon");
                last_bottom = r.bottom;
                let (x, y) = center(r);
                assert_eq!(window.hit(x, y), Some(Hit::Nav(section)));
            }
        }
    }

    #[test]
    fn administrators_sections_are_locked_until_their_page_is_given() {
        let mut window = Window::new(SECTIONS.to_vec(), Section::Firewall, (1024, 768));
        assert!(window.locked());
        let (x, y) = center(window.unlock_rect());
        assert_eq!(window.hit(x, y), Some(Hit::Unlock));
        window.firewall = Some(firewall::Panel::new(Policy::default(), (1024, 768)));
        window.layout();
        assert!(!window.locked());
        // The page fills the right of the window, with no caption of its own.
        let panel = window.firewall.as_ref().unwrap();
        assert_eq!(panel.rect, window.content_rect());
        assert_eq!(window.hit(x, y), Some(Hit::Page));
        let (x, y) = center(panel.close_rect());
        assert_ne!(window.firewall.as_ref().unwrap().hit(x, y), Some(firewall::Hit::Close));
    }

    #[test]
    fn sections_step_round_the_list_the_window_has() {
        let mut window = Window::new(SECTIONS.to_vec(), SECTIONS[0], (1024, 768));
        assert_eq!(window.step(-1), *SECTIONS.last().unwrap());
        window.section = *SECTIONS.last().unwrap();
        assert_eq!(window.step(1), SECTIONS[0]);
        // Without accounts there is no User accounts section to go to.
        let window = Window::new(vec![Section::Firewall], Section::Firewall, (1024, 768));
        assert_eq!(window.step(1), Section::Firewall);
        assert!(window.nav_row(Section::Users).is_none());
    }

    #[test]
    fn dragging_moves_the_pages_with_the_window() {
        let mut window = Window::new(SECTIONS.to_vec(), Section::Firewall, (1024, 768));
        window.firewall = Some(firewall::Panel::new(Policy::default(), (1024, 768)));
        window.layout();
        let (x, y) = center(window.caption_rect());
        window.drag = Some((x - window.rect.left, y - window.rect.top));
        assert!(window.drag_to(x + 30, y + 20, (1024, 768)));
        assert_eq!(window.firewall.as_ref().unwrap().rect, window.content_rect());
        // A smaller screen keeps it on screen.
        window.fit_screen((800, 600));
        assert!(window.rect.right <= 800 && window.rect.bottom <= 600 - taskbar_height());
        assert_eq!(window.firewall.as_ref().unwrap().rect, window.content_rect());
    }
}
