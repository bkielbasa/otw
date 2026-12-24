//! The notification area as one thing: its icons in order, the keyboard
//! in it (Win+B, then the arrows and Enter), and the panel each icon opens
//! (`quick`, drawn and driven by `panel`), with the rules every panel
//! keeps:
//!
//! - a click on an icon opens its panel; a second click on it, Esc, a
//!   click anywhere else or opening another panel closes it, and only one
//!   is ever open;
//! - Win+A opens the quick settings and Win+Alt+D the clock's panel (and
//!   close them again);
//! - opened by a key, the focus is in the panel at once; Esc closes it and
//!   gives the focus back where it was (the icon, after Win+B; else the
//!   window that had it, which never lost it);
//! - the panel shows at once what was last known and reads the system
//!   again while it is open.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::panel::Scale;
use super::quick::{self, ClockText, Outcome, Quick, Snapshot, View};
use super::{bluetooth, clock, network, settings::Section, sound, Button, Key, Mods, PointerOutcome, Shell, TrayEvent, taskbar_height};
use crate::win32::gfx::Rect;
use crate::win32::registry;
use crate::win32::security::Token;
use crate::win32::user::Painter;

/// A notification-area icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayIcon {
    /// ^, the button that shows the programs' icons hidden behind it
    /// (`overflow`, #500).
    Chevron,
    Update,
    Network,
    Bluetooth,
    Speaker,
    /// The microphone, while a program records or it is muted (#501).
    Microphone,
    /// The kernel's test bridge is on (#1787).
    Bridge,
    /// A program's icon (`Shell::set_tray`'s order).
    Program(usize),
    /// The keyboard layout ("ENG", "POL"), with two or more (#505).
    Layout,
    Clock,
    /// The bell: the notification centre (#499).
    Bell,
}

/// The panel page an icon opens, for those that open one.
pub fn view_of(icon: TrayIcon) -> Option<View> {
    match icon {
        TrayIcon::Network => Some(View::Network),
        TrayIcon::Bluetooth => Some(View::Bluetooth),
        TrayIcon::Speaker => Some(View::Main),
        TrayIcon::Microphone => Some(View::Microphone),
        TrayIcon::Clock => Some(View::Clock),
        TrayIcon::Layout => Some(View::Keyboard),
        TrayIcon::Chevron | TrayIcon::Update | TrayIcon::Bridge | TrayIcon::Program(_) | TrayIcon::Bell => None,
    }
}

/// The Settings page an icon's right button opens.
fn settings_of(icon: TrayIcon) -> Option<Section> {
    match icon {
        TrayIcon::Network => Some(Section::Network),
        TrayIcon::Bluetooth => Some(Section::Bluetooth),
        TrayIcon::Speaker | TrayIcon::Microphone => Some(Section::Sound),
        TrayIcon::Clock => Some(Section::DateTime),
        TrayIcon::Layout => Some(Section::Keyboard),
        TrayIcon::Update => Some(Section::Updates),
        TrayIcon::Bell => Some(Section::Notifications),
        TrayIcon::Chevron => Some(Section::Taskbar),
        TrayIcon::Bridge | TrayIcon::Program(_) => None,
    }
}

const REG_DWORD: u32 = 4;

impl Shell {
    // ── The icons ────────────────────────────────────────────────────────

    /// The icons shown, left to right, with where each is (the programs'
    /// on the taskbar; not those behind ^).
    pub(super) fn tray_icons(&self) -> Vec<(TrayIcon, Rect)> {
        let mut icons = Vec::new();
        if let Some(rect) = self.chevron_rect() {
            icons.push((TrayIcon::Chevron, rect));
        }
        if let Some(rect) = self.update_icon_rect() {
            icons.push((TrayIcon::Update, rect));
        }
        if let Some(rect) = self.network_icon_rect() {
            icons.push((TrayIcon::Network, rect));
        }
        if let Some(rect) = self.bluetooth_icon_rect() {
            icons.push((TrayIcon::Bluetooth, rect));
        }
        if let Some(rect) = self.speaker_icon_rect() {
            icons.push((TrayIcon::Speaker, rect));
        }
        if let Some(rect) = self.microphone_icon_rect() {
            icons.push((TrayIcon::Microphone, rect));
        }
        if let Some(rect) = self.bridge_icon_rect() {
            icons.push((TrayIcon::Bridge, rect));
        }
        icons.extend((0..self.tray.len()).filter(|&i| self.on_bar(i)).map(|i| (TrayIcon::Program(i), self.tray_icon_rect(i))));
        if let Some(rect) = self.layout_icon_rect() {
            icons.push((TrayIcon::Layout, rect));
        }
        if self.login.is_none() {
            icons.push((TrayIcon::Clock, self.clock_rect()));
        }
        if let Some(rect) = self.bell_rect() {
            icons.push((TrayIcon::Bell, rect));
        }
        icons
    }

    pub(super) fn tray_icon_rect_of(&self, icon: TrayIcon) -> Option<Rect> {
        self.tray_icons().into_iter().find(|(i, _)| *i == icon).map(|(_, r)| r)
    }

    pub(super) fn tray_icon_at(&self, x: i32, y: i32) -> Option<TrayIcon> {
        self.tray_icons().into_iter().find(|(_, r)| r.contains(x, y)).map(|(i, _)| i)
    }

    /// An icon's tip: its state in a few words (what a screen reader
    /// says for it too).
    pub(super) fn tray_tip(&self, icon: TrayIcon) -> String {
        match icon {
            TrayIcon::Chevron => super::overflow::NAME.to_owned(),
            TrayIcon::Update => self.updates.attention().unwrap_or_default(),
            TrayIcon::Network => self.network_tip(),
            TrayIcon::Bluetooth => bluetooth::tray_tip(),
            TrayIcon::Speaker => crate::audio::mixer::with(|m| sound::tray_tip(m.volume, m.muted)),
            TrayIcon::Microphone => self.mic_seen.tip(),
            TrayIcon::Bridge => super::test_bridge::TIP.to_owned(),
            TrayIcon::Program(index) => self.tray.get(index).map(|item| item.tip.clone()).unwrap_or_default(),
            TrayIcon::Clock => {
                let t = crate::win32::clock::local_now();
                clock::tip(&t, &self.clock_format(), &self.other_clocks())
            }
            TrayIcon::Bell => self.bell_tip(),
            TrayIcon::Layout => super::layouts::tip(self.layouts.active()),
        }
    }

    /// What a screen reader says for what has the keyboard in the
    /// notification area or its panel, if anything there has it.
    pub fn spoken(&self) -> Option<String> {
        if let Some(words) = self.layout_switcher_spoken() {
            return Some(words);
        }
        if let Some(words) = self.switcher_spoken() {
            return Some(words);
        }
        if let Some(words) = self.field_menu_spoken() {
            return Some(words);
        }
        if let Some(launcher) = self.launcher() {
            return Some(launcher.spoken());
        }
        if let Some(words) = self.clip_spoken() {
            return Some(words);
        }
        if let Some(quick) = &self.quick {
            return quick.spoken();
        }
        if let Some(words) = self.notice_spoken() {
            return Some(words);
        }
        if let Some(spoken) = self.overflow_spoken() {
            return Some(spoken);
        }
        let icon = self.tray_focus?;
        if icon == TrayIcon::Chevron {
            return Some(self.chevron_spoken());
        }
        let tip = self.tray_tip(icon).replace('\n', ", ");
        Some(if tip.is_empty() { "Notification area icon".to_owned() } else { format!("{tip}, notification area icon") })
    }

    // ── The user's choices ───────────────────────────────────────────────

    pub(super) fn user_key(&self) -> String {
        self.user.clone().unwrap_or_else(Token::legacy).hkcu().join("\\")
    }

    pub(super) fn quick_key(&self) -> String {
        format!("{}\\{}", self.user_key(), quick::SAVED)
    }

    fn dword(path: &str, value: &str) -> Option<u32> {
        let (_, data) = registry::query(path, value)?;
        Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
    }

    /// The user's own scale: `LogPixels` under their `Control
    /// Panel\Desktop`, as Windows keeps it; None: the recommended one.
    pub(super) fn chosen_dpi(&self) -> Option<u32> {
        crate::win32::dpi::chosen_dpi(Self::dword(&format!("{}\\Control Panel\\Desktop", self.user_key()), "LogPixels"))
    }

    /// The shell's scale: the user's, else the one the screen recommends
    /// (#23). The shell follows a change at once, as Windows' does.
    pub(super) fn panel_scale(&self) -> Scale {
        Scale::from_dpi(Some(crate::win32::dpi::user_dpi(self.chosen_dpi())))
    }

    /// The session's system DPI, for the programs it starts: the user's
    /// scale at log-on (Windows takes a new one at the next sign-in).
    pub(super) fn load_scale(&self) {
        let dpi = crate::win32::dpi::user_dpi(self.chosen_dpi());
        crate::win32::dpi::set_system_dpi(dpi);
        crate::win32::dpi::set_shell_dpi(dpi);
    }

    /// The taskbar's scale: the shell's DPI as last chosen (#23).
    pub(super) fn bar_scale(&self) -> Scale {
        Scale::shell()
    }

    /// The tiles the user chose, in their order.
    fn quick_tiles(&self) -> Vec<quick::Tile> {
        let saved = registry::query(&self.quick_key(), "Tiles").map(|(_, data)| String::from_utf8_lossy(&data).into_owned());
        quick::tile_order(saved.as_deref())
    }

    /// Airplane mode (on?), and whether it turned the Bluetooth radio off.
    pub(super) fn airplane_saved(&self) -> (bool, bool) {
        let key = self.quick_key();
        (Self::dword(&key, "AirplaneMode").unwrap_or(0) != 0, Self::dword(&key, "AirplaneBluetooth").unwrap_or(0) != 0)
    }

    fn save_airplane(&self, on: bool, bluetooth_was_on: bool) {
        let key = self.quick_key();
        registry::set(&key, "AirplaneMode", REG_DWORD, &u32::from(on).to_le_bytes());
        registry::set(&key, "AirplaneBluetooth", REG_DWORD, &u32::from(bluetooth_was_on).to_le_bytes());
        registry::flush();
    }

    // ── The panel ────────────────────────────────────────────────────────

    /// The user's other clocks, now.
    pub(super) fn other_clocks(&self) -> Vec<clock::OtherLine> {
        let (utc, own, format) = (crate::win32::clock::now_us(), crate::win32::clock::zone::current(), self.clock_format());
        self.clock_prefs().clocks.iter().filter_map(|c| clock::other_line(c, utc, &own, &format)).collect()
    }

    /// The system as the panel shows it, now.
    fn quick_snapshot(&self) -> Snapshot {
        let (volume, muted, output, outputs, current_output, auto_switch) = crate::audio::mixer::with(|m| {
            (m.volume, m.muted, m.hardware().map(str::to_owned), quick::output_snaps(&m.outputs), m.outputs.current_id().map(str::to_owned), m.outputs.auto_switch)
        });
        let (mic, recording) = crate::audio::input::with(|r| (r.hardware().is_some().then_some((r.volume, r.muted)), r.recording()));
        let t = crate::win32::clock::local_now();
        let format = self.clock_format();
        let clock = ClockText {
            time: format.time_seconds(t.hour as i32, t.minute as i32, t.second as i32),
            date: format.long_date(t.weekday as usize, t.day as i32, (t.month as usize).saturating_sub(1), t.year as i32),
            today: crate::win32::clock::calendar::Date::of_system(&t),
            format,
            week_numbers: self.clock_prefs().week_numbers,
            others: self.other_clocks(),
            holidays: self.clock_prefs().holidays_shown(&crate::win32::clock::zone::current()),
        };
        Snapshot {
            bluetooth: crate::platform::bluetooth::status(),
            cards: crate::win32::netcfg::cards(),
            volume,
            muted,
            output,
            outputs,
            current_output,
            auto_switch,
            mic,
            recording,
            airplane: self.airplane_saved().0,
            clock,
            net: self.net_snapshot(),
            layouts: self.layouts.prefs.layouts.clone(),
            layout: self.layouts.active(),
            dark: crate::win32::theme::mode() == crate::win32::theme::Mode::Dark,
            night: self.night.settings.on,
            access: crate::win32::access::current(),
        }
    }

    /// Open the panel on `view`, for `icon` (none: the shortcut's, right
    /// at the speaker's or the clock's place). `keyboard`: the focus goes
    /// into it.
    pub(super) fn open_panel(&mut self, view: View, icon: Option<TrayIcon>, keyboard: bool) {
        let fallback = match view {
            View::Clock => TrayIcon::Clock,
            View::Keyboard => TrayIcon::Layout,
            _ => TrayIcon::Speaker,
        };
        let anchor = icon.or(Some(fallback)).and_then(|i| self.tray_icon_rect_of(i)).unwrap_or_else(|| self.clock_rect());
        self.menu = None;
        self.tray_focus = None;
        self.close_centre();
        self.close_overflow();
        let mut quick = Quick::open(view, anchor, self.screen, taskbar_height(), self.panel_scale(), self.quick_snapshot(), self.quick_tiles(), keyboard);
        quick.read_at = Some(crate::shell::now());
        self.quick = Some(quick);
        self.quick_root = view;
    }

    /// Close the panel: `back` gives the keyboard back to the icon it
    /// came from (Esc after Win+B).
    pub(super) fn close_panel(&mut self, back: bool) {
        if self.quick.take().is_some() && back {
            self.tray_focus = self.quick_return;
        }
        self.quick_return = None;
    }

    /// Open `view`, or close the panel when it is the one open.
    fn toggle_panel(&mut self, view: View, icon: Option<TrayIcon>, keyboard: bool) {
        if self.quick.is_some() && self.quick_root == view {
            self.close_panel(false);
        } else {
            self.open_panel(view, icon, keyboard);
        }
    }

    /// A click on an icon that opens a panel.
    pub(super) fn tray_click(&mut self, icon: TrayIcon, button: Button) {
        if button == Button::Right {
            self.close_panel(false);
            if let Some(section) = settings_of(icon) {
                self.open_settings(section);
            }
            return;
        }
        if let Some(view) = view_of(icon) {
            self.quick_return = None;
            self.toggle_panel(view, Some(icon), false);
        }
    }

    /// Read the system again into the open panel.
    pub(super) fn refresh_panel(&mut self) -> bool {
        if self.quick.is_none() {
            return false;
        }
        let snap = self.quick_snapshot();
        self.quick.as_mut().is_some_and(|q| q.show(snap, crate::shell::now()))
    }

    /// Time passed: the open panel reads the system again now and then,
    /// and says when a radio did not follow. Returns whether it changed.
    pub(super) fn tick_panel(&mut self, now: std::time::Instant) -> bool {
        let Some(quick) = &mut self.quick else {
            return false;
        };
        if quick.net_scan_due(now) {
            crate::platform::wifi::request(crate::platform::wifi::Request::Scan);
        }
        if quick.read_at.is_some_and(|at| now.duration_since(at) < quick::REFRESH) {
            return quick.tick(now);
        }
        let snap = self.quick_snapshot();
        self.quick.as_mut().is_some_and(|q| q.show(snap, now))
    }

    /// Do what the panel asked (or the launcher, its radios).
    pub(super) fn panel_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing | Outcome::Redraw => {}
            Outcome::Close => self.close_panel(true),
            Outcome::Bluetooth(request) => {
                self.bt_watch.asked(&request, crate::shell::now());
                crate::platform::bluetooth::request(request);
                bluetooth::forget_tray();
                self.refresh_panel();
            }
            Outcome::Volume { volume, muted } => {
                crate::audio::mixer::with(|m| m.set_master(volume.clamp(0.0, 1.0), muted));
                self.refresh_panel();
            }
            // Where sound plays (#501): at once, every program's streams
            // with it (the drivers route the one mix there); kept, as the
            // levels are, once things are still.
            Outcome::Output(id) => {
                crate::audio::mixer::with(|m| m.choose_output(&id));
                self.refresh_panel();
            }
            Outcome::AutoSwitch(on) => {
                crate::audio::mixer::with(|m| {
                    m.outputs.auto_switch = on;
                    m.generation = m.generation.wrapping_add(1);
                });
                self.refresh_panel();
            }
            Outcome::Mic { volume, muted } => {
                crate::audio::input::with(|r| r.set_level(volume, muted));
                self.tick_microphone();
                self.refresh_panel();
            }
            Outcome::OpenProgram(pid) => {
                self.close_panel(false);
                self.open_program(pid);
            }
            Outcome::Airplane(on) => {
                let status = crate::platform::bluetooth::status();
                let (_, remembered) = self.airplane_saved();
                let (requests, remember) = quick::airplane(on, &status, remembered);
                for request in requests {
                    self.bt_watch.asked(&request, crate::shell::now());
                    crate::platform::bluetooth::request(request);
                }
                bluetooth::forget_tray();
                self.save_airplane(on, remember);
                // Wi-Fi too, and back as it was.
                let key = self.quick_key();
                let remembered = Self::dword(&key, "AirplaneWifi").unwrap_or(0) != 0;
                let (requests, remember) = super::wlan::airplane(on, &crate::platform::wifi::status(), remembered);
                for request in requests {
                    crate::platform::wifi::request(request);
                }
                registry::set(&key, "AirplaneWifi", REG_DWORD, &u32::from(remember).to_le_bytes());
                registry::flush();
                self.refresh_panel();
            }
            // The panel goes first: the screen is taken without it.
            Outcome::Screenshot => {
                self.close_panel(false);
                self.start_capture(super::screenshots::After::Pick(None), 0);
            }
            Outcome::Net(ask) => {
                self.net_ask(ask);
                network::forget_tray();
                self.refresh_panel();
            }
            Outcome::Settings(section) => {
                self.close_panel(false);
                self.open_settings(section);
                self.focus_settings();
            }
            Outcome::AllSettings => {
                self.close_panel(false);
                self.open_settings_home();
                self.focus_settings();
            }
            // A layout picked: on, and the panel closes (back to the icon
            // when the keyboard opened it).
            Outcome::Layout(hkl) => {
                self.layouts.switch_to(hkl, false);
                self.close_panel(true);
            }
            // The tiles as edited (#555): kept as the user's.
            Outcome::SaveTiles(tiles) => {
                registry::set_string(&self.quick_key(), "Tiles", quick::tiles_text(&tiles).as_bytes());
                registry::flush();
                self.refresh_panel();
            }
            Outcome::NightLight(on) => {
                self.set_night(super::night::Settings { on, ..self.night.settings });
                self.refresh_panel();
            }
            Outcome::Access(access) => {
                self.set_access(access);
                self.refresh_panel();
            }
            Outcome::DarkMode(dark) => {
                self.set_look(if dark { crate::win32::theme::Mode::Dark } else { crate::win32::theme::Mode::Light });
                self.refresh_panel();
            }
        }
    }

    /// A button press with the panel open: Some when the panel took it (in
    /// the panel). A press elsewhere closes it and goes on to what is
    /// there, but on an icon that opens a panel the icon's click decides.
    pub(super) fn panel_down(&mut self, x: i32, y: i32, button: Button) -> Option<PointerOutcome> {
        let quick = self.quick.as_mut()?;
        if quick.rect.contains(x, y) {
            if button == Button::Left {
                let outcome = quick.press_with(x, y, self.mods, crate::shell::now());
                self.panel_outcome(outcome);
            }
            return Some(PointerOutcome::Handled);
        }
        if !self.tray_icon_at(x, y).is_some_and(|icon| view_of(icon).is_some()) {
            self.close_panel(false);
        }
        None
    }

    /// The pointer moved: the volume's knob, if held, and what is under
    /// the pointer. Whether the panel changed.
    pub(super) fn panel_move(&mut self, x: i32, y: i32) -> bool {
        let Some(quick) = self.quick.as_mut() else {
            return false;
        };
        if let Some(outcome) = quick.drag(x) {
            self.panel_outcome(outcome);
            return true;
        }
        // A tile held while editing them (#555) goes where the pointer is.
        if quick.editing.as_ref().is_some_and(|e| e.held.is_some()) {
            quick.drag_tile(x, y);
            return true;
        }
        quick.hover(x, y)
    }

    /// The button let go: the knob too.
    pub(super) fn panel_up(&mut self) -> bool {
        self.quick.as_mut().is_some_and(|q| std::mem::take(&mut q.dragging) | q.drop_tile())
    }

    /// A key with the panel open (it has the keyboard).
    pub(super) fn panel_key(&mut self, key: Key, mods: Mods) -> bool {
        let Some(quick) = self.quick.as_mut() else {
            return false;
        };
        let outcome = quick.key(key, mods, crate::shell::now());
        self.panel_outcome(outcome);
        true
    }

    pub(super) fn paint_panel(&self, p: &mut Painter<'_>) {
        if let Some(quick) = &self.quick {
            quick.paint(p);
        }
    }

    // ── The keyboard ─────────────────────────────────────────────────────

    /// A key with the logo key held: the notification area's shortcuts.
    pub(super) fn logo_shortcut(&mut self, key: Key, mods: Mods) -> bool {
        if self.login.is_some() || self.dialog.is_some() {
            return false;
        }
        match key {
            Key::Char('a' | 'A') if !mods.alt => {
                self.quick_return = None;
                if self.quick.is_some() && self.quick_root != View::Clock {
                    self.close_panel(false);
                } else {
                    self.open_panel(View::Main, None, true);
                }
                true
            }
            Key::Char('d' | 'D') if mods.alt => {
                self.quick_return = None;
                self.toggle_panel(View::Clock, Some(TrayIcon::Clock), true);
                true
            }
            // Win+N: the notification centre (and closes it again).
            Key::Char('n' | 'N') if !mods.alt => {
                self.quick_return = None;
                if self.notify.centre.is_some() {
                    self.close_centre();
                } else {
                    self.open_centre(true);
                }
                true
            }
            // Win+Shift+V: the keyboard to the cards shown.
            Key::Char('v' | 'V') if mods.shift && !mods.alt => self.focus_banners(),
            // Win+V: clipboard history (#503).
            Key::Char('v' | 'V') if !mods.alt && !mods.ctrl => {
                self.close_panel(false);
                self.close_overflow();
                self.toggle_clip_history();
                true
            }
            // Win+R: the Run dialog, as on Windows.
            Key::Char('r' | 'R') if !mods.alt => {
                self.close_panel(false);
                self.menu = None;
                self.execute(super::Command::Run, super::Place::Desktop);
                true
            }
            // Win+E: a folder window (My Computer); Win+I: Settings, as on
            // Windows.
            Key::Char('e' | 'E') if !mods.alt && !mods.ctrl && !mods.shift => {
                self.close_panel(false);
                self.menu = None;
                self.close_grid();
                self.execute(super::Command::Explore(Vec::new()), super::Place::Desktop);
                true
            }
            Key::Char('i' | 'I') if !mods.alt && !mods.ctrl && !mods.shift => {
                self.close_panel(false);
                self.menu = None;
                self.close_grid();
                self.execute(super::Command::Settings(None), super::Place::Desktop);
                true
            }
            Key::Char('b' | 'B') if !mods.alt => {
                self.close_panel(false);
                self.close_overflow();
                self.menu = None;
                self.tray_focus = self.tray_icons().first().map(|(icon, _)| *icon);
                true
            }
            // Win+1..9: the taskbar's Nth program; Win+T: the keyboard to
            // its buttons (#1797).
            Key::Char(n @ '1'..='9') if !mods.alt && !mods.ctrl => self.dock_number(n as usize - '0' as usize),
            Key::Char('t' | 'T') if !mods.alt && !mods.ctrl => self.dock_focus(),
            _ => false,
        }
    }

    /// A key with an icon of the notification area focused (Win+B).
    pub(super) fn tray_key(&mut self, key: Key, mods: Mods) -> bool {
        let icons: Vec<TrayIcon> = self.tray_icons().into_iter().map(|(icon, _)| icon).collect();
        let Some(at) = self.tray_focus.and_then(|focus| icons.iter().position(|i| *i == focus)) else {
            self.tray_focus = None;
            return false;
        };
        match key {
            Key::Left | Key::Up => self.tray_focus = Some(icons[at.saturating_sub(1)]),
            Key::Right | Key::Down => self.tray_focus = Some(icons[(at + 1).min(icons.len() - 1)]),
            Key::Home => self.tray_focus = icons.first().copied(),
            Key::End => self.tray_focus = icons.last().copied(),
            Key::Escape | Key::Tab => self.tray_focus = None,
            // The menu key or Shift+F10: a program's icon gets
            // WM_CONTEXTMENU; the shell's own open their Settings page, as
            // their right button does.
            Key::Apps | Key::F10 if key == Key::Apps || mods.shift => {
                let icon = icons[at];
                if let TrayIcon::Program(index) = icon {
                    self.program_icon_key(index, TrayEvent::ContextKey);
                } else {
                    self.tray_focus = None;
                    self.tray_click(icon, Button::Right);
                }
            }
            Key::Enter | Key::Char(' ') => {
                let icon = icons[at];
                match (icon, view_of(icon)) {
                    (_, Some(view)) => {
                        self.open_panel(view, Some(icon), true);
                        self.quick_return = Some(icon);
                    }
                    (TrayIcon::Bell, None) => {
                        self.open_centre(true);
                        self.quick_return = Some(icon);
                    }
                    (TrayIcon::Update, None) => {
                        self.tray_focus = None;
                        self.dismiss_app_banners(super::notice::UPDATES);
                        self.open_settings(Section::Updates);
                        self.focus_settings();
                    }
                    // A program's icon: NIN_KEYSELECT (or a click, for a
                    // program of version 0), and the keyboard is its.
                    (TrayIcon::Program(index), None) => self.program_icon_key(index, TrayEvent::KeySelect),
                    // ^: the grid of hidden icons, the keyboard in it.
                    (TrayIcon::Chevron, None) => self.open_overflow(true),
                    _ => {}
                }
            }
            _ => {}
        }
        true
    }

    // ── Programs' icons ──────────────────────────────────────────────────

    /// A key on program icon `index`: for its program, at the icon (where
    /// `WM_CONTEXTMENU`'s menu goes); the keyboard leaves the
    /// notification area for the program's menu.
    fn program_icon_key(&mut self, index: usize, event: TrayEvent) {
        let rect = self.tray_icon_rect(index);
        self.tray_focus = None;
        self.push_tray_event(index, event, (rect.left + rect.width() / 2, rect.top + rect.height() / 2));
    }

    pub(super) fn push_tray_event(&mut self, index: usize, event: TrayEvent, at: (i32, i32)) {
        // (A desktop that does not take them keeps only the latest.)
        if self.tray_events.len() >= 64 {
            self.tray_events.remove(0);
        }
        self.tray_events.push((index, event, at));
    }

    /// The pointer at (x, y): over a program's icon its program hears the
    /// move, and, if it draws its own tip, when the pointer comes onto and
    /// leaves the icon.
    pub(super) fn program_icon_hover(&mut self, x: i32, y: i32) {
        let over = self.program_icon_at(x, y);
        if over != self.tray_popup {
            self.tray_popup_clicked = None;
            if let Some(old) = self.tray_popup.filter(|&i| self.tray.get(i).is_some_and(|t| t.own_tip)) {
                self.push_tray_event(old, TrayEvent::PopupClose, (x, y));
            }
            if let Some(new) = over.filter(|&i| self.tray[i].own_tip) {
                self.push_tray_event(new, TrayEvent::PopupOpen, (x, y));
            }
            self.tray_popup = over;
        }
        if let Some(index) = over {
            self.push_tray_event(index, TrayEvent::Move, (x, y));
        }
    }

    /// What happened to the programs' icons besides clicks (moves, the
    /// keyboard, popups), oldest first, each with its icon (`set_tray`'s
    /// order) and where (screen coordinates).
    pub fn take_tray_events(&mut self) -> Vec<(usize, TrayEvent, (i32, i32))> {
        std::mem::take(&mut self.tray_events)
    }

    /// Where the programs' icons are, in `set_tray`'s order
    /// (`Shell_NotifyIconGetRect`).
    pub fn program_icon_rects(&self) -> Vec<Rect> {
        (0..self.tray.len()).map(|i| self.tray_icon_rect(i)).collect()
    }

    /// How the programs' icons are laid out (`Shell_NotifyIconGetRect`
    /// right after `NIM_ADD`, #564): the last on the taskbar is beside the
    /// clock whatever their number, each before it a slot further left,
    /// after ^ and the system's icons; a new icon goes behind ^ unless
    /// the user keeps it on the taskbar (#599).
    pub fn program_icon_slots(&self) -> crate::win32::notifyicon::Slots {
        use crate::win32::notifyicon::{normal_path, Kept, Slots};
        // (The slot after the last on the taskbar, as it is now, is where
        // the last one is once the taskbar has grown a slot.)
        let next = self.bar_rect(self.bar_count());
        let stride = self.tray_slot();
        let last = next.offset(-stride, 0);
        let (show_all, kept) = self.kept_icons();
        let kept = kept.into_iter().map(|s| Kept { exe: normal_path(&s.exe), id: s.id, guid: s.guid }).collect();
        Slots { last, stride, own: self.own_tray_icons(), show_all, kept, grid_open: self.overflow_open() }
    }

    /// `NIM_SETFOCUS`: the keyboard back on program icon `index`, as
    /// after Win+B.
    pub fn focus_program_icon(&mut self, index: usize) -> bool {
        if index >= self.tray.len() || self.login.is_some() {
            return false;
        }
        self.close_panel(false);
        self.menu = None;
        if self.on_bar(index) {
            self.close_overflow();
            self.tray_focus = Some(TrayIcon::Program(index));
        } else {
            // Behind ^: the grid opens with the keyboard on it.
            self.focus_overflowed(index);
        }
        true
    }
}
