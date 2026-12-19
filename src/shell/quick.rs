//! What the notification area's panel (`panel`) shows: the quick settings
//! (Win+A, or a click on the speaker), with a tile for each radio and the
//! network, the volume and a way to Settings; their lists (the Bluetooth
//! icon opens its list, the network icon its own); the sound's page; and
//! the clock's panel (Win+Alt+D, or a click on the clock).
//!
//! Honest: a tile shows the state the hardware reports, never the one
//! asked for. While a change is on its way it says so ("Turning on…"), and
//! if the hardware does not follow it says why in plain words. Tiles for
//! hardware the computer lacks are not shown (no Wi-Fi tile without a
//! Wi-Fi card, no Bluetooth tile without an adapter).
//!
//! The panel changes nothing itself: what the user asks becomes an
//! [`Outcome`] for the shell, which reads the system again into a
//! [`Snapshot`] and shows it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::bt_panel;
use super::clock::{self, Calendar};
use super::net_panel::{self, NetSnap, NetUi};
pub use super::clock::ClockText;
use super::icons::{self, Builtin};
use super::panel::{self, Focus, Item, KeyAct, Point, Role, Scale, TEXT};
use super::settings::Section;
use super::{sound, Key, Mods};
use crate::platform::bluetooth::{Request, Status};
use crate::platform::netcard::CardStatus;
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// How long a radio may take to follow a switch before the panel says it
/// did not.
pub const CHANGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);
/// How often an open panel reads the system again.
pub const REFRESH: std::time::Duration = std::time::Duration::from_millis(250);
/// The volume one arrow key moves (a Page key five times as much).
pub const STEP: f32 = 0.02;

// Sizes at 100 %.
const WIDTH: i32 = 384;
const PAD: i32 = 12;
const GAP: i32 = 8;
const TILE_H: i32 = 64;
const MORE_W: i32 = 28;
const ROW_H: i32 = 32;
const FOOTER_H: i32 = 48;
const HEADER_H: i32 = 40;
const LINE_H: i32 = 18;
/// A keyboard layout's row.
const LAYOUT_H: i32 = 40;

// ── What it shows ───────────────────────────────────────────────────────

/// The panel's pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// The quick settings.
    Main,
    Bluetooth,
    Network,
    Sound,
    /// The clock's panel.
    Clock,
    /// The keyboard layouts' (the input indicator's, #505).
    Keyboard,
}

impl View {
    pub fn title(self) -> &'static str {
        match self {
            Self::Main => "Quick settings",
            Self::Bluetooth => "Bluetooth",
            Self::Network => "Network",
            Self::Sound => "Sound",
            Self::Clock => "Clock",
            Self::Keyboard => "Keyboard layout",
        }
    }
}

/// A quick-settings tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    /// Wi-Fi's switch, and its arrow to the networks (with a Wi-Fi card).
    Wifi,
    /// The cable's connection (without Wi-Fi): opens the Network page.
    Network,
    Bluetooth,
    Airplane,
    /// Take a screenshot (#504): the capture overlay, the panel closed.
    Screenshot,
    /// The system's look (#552): on, dark; off, light.
    DarkMode,
}

impl Tile {
    pub fn key(self) -> &'static str {
        match self {
            Self::Wifi => "wifi",
            Self::Network => "network",
            Self::Bluetooth => "bluetooth",
            Self::Airplane => "airplane",
            Self::Screenshot => "screenshot",
            Self::DarkMode => "darkmode",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Wifi => "Wi-Fi",
            Self::Network => "Network",
            Self::Bluetooth => "Bluetooth",
            Self::Airplane => "Airplane mode",
            Self::Screenshot => "Screenshot",
            Self::DarkMode => "Dark mode",
        }
    }

    /// The page its arrow opens, if it has one.
    fn page(self) -> Option<View> {
        match self {
            Self::Wifi | Self::Network => Some(View::Network),
            Self::Bluetooth => Some(View::Bluetooth),
            Self::Airplane | Self::Screenshot | Self::DarkMode => None,
        }
    }
}

/// The tiles, in the order shown when the user chose none.
pub const DEFAULT_TILES: [Tile; 6] = [Tile::Wifi, Tile::Network, Tile::Bluetooth, Tile::Airplane, Tile::DarkMode, Tile::Screenshot];

/// The tiles the user chose, in their order ("bluetooth,airplane"): names
/// it does not know are left out; nothing chosen gives the defaults.
pub fn tile_order(saved: Option<&str>) -> Vec<Tile> {
    let Some(saved) = saved.filter(|s| !s.trim().is_empty()) else {
        return DEFAULT_TILES.to_vec();
    };
    let mut tiles = Vec::new();
    for name in saved.split(',') {
        if let Some(tile) = DEFAULT_TILES.iter().copied().find(|t| t.key().eq_ignore_ascii_case(name.trim())) {
            if !tiles.contains(&tile) {
                tiles.push(tile);
            }
        }
    }
    tiles
}

/// The system as the panel shows it, read by the shell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub bluetooth: Status,
    pub cards: Vec<CardStatus>,
    pub volume: f32,
    pub muted: bool,
    /// The sound card, if one plays.
    pub output: Option<String>,
    pub airplane: bool,
    pub clock: ClockText,
    /// Wi-Fi, the internet, the remembered networks (`net_panel`).
    pub net: NetSnap,
    /// The user's keyboard layouts (HKLs, in order) and the one on.
    pub layouts: Vec<u32>,
    pub layout: u32,
    /// The system's look is dark (#552).
    pub dark: bool,
}

impl Snapshot {
    /// The tiles this computer has, of those the user chose.
    pub fn tiles(&self, chosen: &[Tile]) -> Vec<Tile> {
        chosen
            .iter()
            .copied()
            .filter(|tile| match tile {
                Tile::Wifi => self.net.wifi.present,
                // Without Wi-Fi, its tile leads to the cable.
                Tile::Network => !self.cards.is_empty() && !self.net.wifi.present,
                Tile::Bluetooth => self.bluetooth.present,
                // Airplane mode with a radio to turn off.
                Tile::Airplane => self.bluetooth.present || self.net.wifi.present,
                Tile::Screenshot | Tile::DarkMode => true,
            })
            .collect()
    }
}

/// The network tile's state: the first card's, short.
fn network_state(cards: &[CardStatus]) -> &'static str {
    match cards.first() {
        Some(CardStatus { link: false, .. }) => "No cable",
        Some(CardStatus { address: Some(_), .. }) => "Connected",
        _ => "Connecting…",
    }
}

/// A radio switched by the user, on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub want: bool,
    pub since: std::time::Instant,
}

/// What a click or key asks the shell to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    /// Ask the Bluetooth adapter (then read it again).
    Bluetooth(Request),
    /// Set the master volume and mute.
    Volume { volume: f32, muted: bool },
    /// Turn airplane mode on or off.
    Airplane(bool),
    /// Open a Settings page (and close the panel).
    Settings(Section),
    /// Open Settings at its start.
    AllSettings,
    /// What the Network page asks (`net_panel`).
    Net(net_panel::Ask),
    /// Take a screenshot (the panel closes first).
    Screenshot,
    /// Switch to this keyboard layout (the panel closes).
    Layout(u32),
    /// The system's look: dark (true) or light (#552).
    DarkMode(bool),
}

/// The ids of the panel's items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    Tile(Tile),
    /// A tile's arrow to its list.
    More(Tile),
    Mute,
    Volume,
    /// The arrow by the volume: the Sound page of the panel.
    SoundMore,
    AllSettings,
    Back,
    BluetoothSwitch,
    /// A part of the Bluetooth page (`bt_panel`).
    Bt(bt_panel::Part),
    Link(Section),
    /// Text: the `n`th of the page.
    Text(u8),
    /// A part of the clock's page.
    Clock(clock::Part),
    /// A part of the Network page.
    Net(net_panel::Part),
    /// A keyboard layout (its HKL).
    Layout(u32),
}

/// Which way the volume row is laid out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum VolumeRow {
    WithMore,
    Plain,
}

// ── The panel ────────────────────────────────────────────────────────────

/// The open panel.
#[derive(Clone, Debug)]
pub struct Quick {
    pub view: View,
    /// The icon it belongs to (it stays right-aligned to it).
    pub anchor: Rect,
    pub screen: (i32, i32),
    pub taskbar: i32,
    pub scale: Scale,
    pub rect: Rect,
    pub focus: Focus<Id>,
    /// Under the pointer.
    pub hot: Option<Id>,
    /// The volume's knob is held.
    pub dragging: bool,
    pub snap: Snapshot,
    /// The user's tiles, in order.
    pub chosen: Vec<Tile>,
    pub bluetooth_change: Option<Change>,
    /// Why the radio did not follow, in words.
    pub bluetooth_failed: Option<String>,
    /// When the system was last read.
    pub read_at: Option<std::time::Instant>,
    /// The clock page's calendar.
    pub calendar: Calendar,
    /// The Bluetooth page's own state (`bt_panel`).
    pub bt: bt_panel::State,
    /// The Network page's own state.
    pub net: NetUi,
}

impl Quick {
    /// Open on `view` for the icon `anchor`. `keyboard`: opened by a key,
    /// so the first item has the focus, shown.
    pub fn open(view: View, anchor: Rect, screen: (i32, i32), taskbar: i32, scale: Scale, snap: Snapshot, chosen: Vec<Tile>, keyboard: bool) -> Self {
        let snap_today = snap.clock.today;
        let mut quick = Self {
            view,
            anchor,
            screen,
            taskbar,
            scale,
            rect: Rect::sized(0, 0, 1, 1),
            focus: Focus::default(),
            hot: None,
            dragging: false,
            snap,
            chosen,
            bluetooth_change: None,
            bluetooth_failed: None,
            read_at: None,
            calendar: Calendar::new(snap_today),
            bt: bt_panel::State::default(),
            net: NetUi { password: super::Edit::secret(), ..NetUi::default() },
        };
        quick.net_follow(crate::shell::now());
        quick.place();
        if keyboard && view == View::Clock {
            quick.focus_today();
        } else if keyboard && view == View::Keyboard {
            // On the layout that is on.
            quick.focus = Focus { id: Some(Id::Layout(quick.snap.layout)), ring: true };
            quick.focus.settle(&quick.items());
        } else if keyboard {
            quick.focus = Focus::first(&quick.items());
        }
        quick
    }

    /// Put the panel where its size goes (after a change of page or of
    /// what it lists).
    pub fn place(&mut self) {
        let width = self.scale.px(if self.view == View::Clock { clock::WIDTH } else { WIDTH });
        let (_, height) = self.layout(Rect::sized(0, 0, width, i32::MAX / 4));
        self.rect = panel::place(self.anchor, (width, height), self.screen, self.taskbar, self.scale);
    }

    /// The items, where they are now. Those the panel was cut too short
    /// for (a small screen at a large scale) are left out.
    pub fn items(&self) -> Vec<Item<Id>> {
        let (items, _) = self.layout(self.rect);
        let bottom = self.rect.bottom;
        items.into_iter().filter(|i| i.rect.bottom <= bottom).collect()
    }

    /// Show another page.
    pub fn go(&mut self, view: View) {
        let keyboard = self.focus.ring;
        let back_to = if view == View::Main { self.back_target() } else { None };
        self.view = view;
        self.bt.left(view);
        self.hot = None;
        self.dragging = false;
        self.place();
        let items = self.items();
        self.focus = if keyboard { Focus::first(&items) } else { Focus::default() };
        if let Some(id) = back_to.filter(|_| keyboard) {
            self.focus.id = Some(id);
        }
    }

    /// Where the focus goes back to on the first page: the arrow the page
    /// was opened by.
    fn back_target(&self) -> Option<Id> {
        match self.view {
            View::Bluetooth => Some(Id::More(Tile::Bluetooth)),
            View::Network if self.snap.net.wifi.present => Some(Id::More(Tile::Wifi)),
            View::Network => Some(Id::Tile(Tile::Network)),
            View::Sound => Some(Id::SoundMore),
            _ => None,
        }
    }

    // ── Keeping up with the system ───────────────────────────────────────

    /// The system as read now. Returns whether the panel changed.
    pub fn show(&mut self, snap: Snapshot, now: std::time::Instant) -> bool {
        self.read_at = Some(now);
        let mut changed = false;
        if let Some(change) = self.bluetooth_change {
            if snap.bluetooth.powered == change.want || !snap.bluetooth.present {
                self.bluetooth_change = None;
                changed = true;
            }
        }
        if snap != self.snap {
            self.calendar.see_today(snap.clock.today);
            self.snap = snap;
            self.net_follow(now);
            changed = true;
        }
        changed |= self.bt_seen(now);
        if changed {
            self.place();
            let items = self.items();
            self.focus.settle(&items);
        }
        changed | self.tick(now)
    }

    /// Time passed: a radio that has not followed its switch by now has
    /// failed. Returns whether the panel changed.
    pub fn tick(&mut self, now: std::time::Instant) -> bool {
        // Both pages' timers run (no short circuit).
        let pages = self.bt_tick(now) | self.net_tick(now);
        let Some(change) = self.bluetooth_change else {
            return pages;
        };
        if now.duration_since(change.since) < CHANGE_TIMEOUT {
            return pages;
        }
        self.bluetooth_change = None;
        self.bluetooth_failed = Some(if change.want {
            "Bluetooth didn't turn on: the adapter isn't answering. Unplug it and plug it back in, or restart the computer.".into()
        } else {
            "Bluetooth didn't turn off: the adapter isn't answering. Unplug it to stop it.".into()
        });
        true
    }

    /// The Bluetooth radio's state in words: what it is, or that it is
    /// changing.
    pub fn bluetooth_state(&self) -> String {
        if let Some(change) = self.bluetooth_change {
            return if change.want { "Turning on…" } else { "Turning off…" }.into();
        }
        let status = &self.snap.bluetooth;
        if !status.powered {
            return "Off".into();
        }
        match status.devices.iter().filter(|d| d.connected).count() {
            0 => "On".into(),
            n => format!("On, {n} connected"),
        }
    }

    // ── Layout ───────────────────────────────────────────────────────────

    /// The items of the page laid out in `rect` (its height is ignored),
    /// and the height they take.
    fn layout(&self, rect: Rect) -> (Vec<Item<Id>>, i32) {
        let s = self.scale;
        let (left, right) = (rect.left + s.px(PAD), rect.right - s.px(PAD));
        let mut y = rect.top + s.px(PAD);
        let mut items = Vec::new();
        let mut texts = 0u8;
        let mut text = |items: &mut Vec<Item<Id>>, r: Rect, name: String, state: String| {
            items.push(Item::new(Id::Text(texts), r, Role::Text, name, state));
            texts += 1;
        };
        let line = s.px(LINE_H);
        match self.view {
            View::Main => {
                let tiles = self.snap.tiles(&self.chosen);
                let columns = 3;
                let tile_w = (right - left - (columns - 1) * s.px(GAP)) / columns;
                for (index, tile) in tiles.iter().enumerate() {
                    let (row, column) = ((index as i32) / columns, (index as i32) % columns);
                    let r = Rect::sized(left + column * (tile_w + s.px(GAP)), y + row * (s.px(TILE_H) + s.px(GAP)), tile_w, s.px(TILE_H));
                    items.extend(self.tile_items(*tile, r));
                }
                if !tiles.is_empty() {
                    let rows = (tiles.len() as i32 + columns - 1) / columns;
                    y += rows * (s.px(TILE_H) + s.px(GAP)) - s.px(GAP) + s.px(16);
                }
                y = self.volume_row(&mut items, left, right, y, VolumeRow::WithMore) + s.px(16);
                // The footer: the way to every setting.
                let gear = s.px(ROW_H);
                y += s.px(1);
                items.push(Item::new(Id::AllSettings, Rect::sized(right - gear, y + (s.px(FOOTER_H) - gear) / 2, gear, gear), Role::Button, "All settings", ""));
                y += s.px(FOOTER_H);
                (items, y - rect.top)
            }
            View::Clock => {
                let bottom = self.clock_layout(&mut items, left, right, y);
                (items, bottom + s.px(PAD) - rect.top)
            }
            View::Keyboard => {
                // The title (painted), the layouts, how to switch, the
                // way to Settings.
                y += s.px(HEADER_H) - s.px(8);
                let count = self.snap.layouts.len();
                for (index, &hkl) in self.snap.layouts.iter().enumerate() {
                    let layout = crate::win32::kbdlayout::of(hkl);
                    let chosen = if hkl == self.snap.layout { "selected" } else { "not selected" };
                    items.push(Item::new(Id::Layout(hkl), Rect::sized(left, y, right - left, s.px(LAYOUT_H)), Role::Radio, format!("{}, {}", layout.name, layout.language), format!("{chosen}, {} of {count}", index + 1)));
                    y += s.px(LAYOUT_H) + s.px(2);
                }
                y += s.px(8);
                let hint = "Windows logo key + Space switches to the next layout.";
                let lines = panel::wrap(hint, right - left, TEXT, s).len().max(1) as i32;
                text(&mut items, Rect::sized(left, y, right - left, lines * line), hint.into(), String::new());
                y += lines * line + s.px(10);
                y = self.link(&mut items, left, y, Section::Keyboard, "Keyboard settings");
                (items, y + s.px(PAD) - rect.top)
            }
            view => {
                // A page: back, its title, then what it lists.
                let back = s.px(ROW_H);
                items.push(Item::new(Id::Back, Rect::sized(left, y + (s.px(HEADER_H) - back) / 2, back, back), Role::Back, "Back to quick settings", ""));
                y += s.px(HEADER_H) + s.px(4);
                match view {
                    View::Bluetooth => y = self.bluetooth_page(&mut items, &mut text, left, right, y),
                    View::Network => y = self.network_page(&mut items, left, right, y),
                    View::Sound => {
                        let output = match &self.snap.output {
                            Some(card) => format!("Speakers on the {card} sound card"),
                            None => "No sound card: sound plays silently".into(),
                        };
                        let lines = panel::wrap(&output, right - left, TEXT, s).len().max(1) as i32;
                        text(&mut items, Rect::sized(left, y, right - left, lines * line), "Output".into(), output);
                        y += lines * line + s.px(12);
                        y = self.volume_row(&mut items, left, right, y, VolumeRow::Plain) + s.px(16);
                        y = self.link(&mut items, left, y, Section::Sound, "Sound settings");
                    }
                    _ => unreachable!(),
                }
                (items, y + s.px(PAD) - rect.top)
            }
        }
    }

    /// A tile's items: the tile, and its arrow when it has a list.
    fn tile_items(&self, tile: Tile, r: Rect) -> Vec<Item<Id>> {
        let s = self.scale;
        match tile {
            Tile::Network => vec![Item::new(Id::Tile(tile), r, Role::Button, "Network", network_state(&self.snap.cards))],
            Tile::Wifi => {
                let more = s.px(MORE_W);
                let main = Rect::new(r.left, r.top, r.right - more, r.bottom);
                let arrow = Rect::new(r.right - more, r.top, r.right, r.bottom);
                vec![
                    Item::new(Id::Tile(tile), main, Role::Toggle, tile.name(), self.wifi_state()).disabled(self.net.switch.is_some() || self.snap.airplane),
                    Item::new(Id::More(tile), arrow, Role::Button, "Wi-Fi networks", ""),
                ]
            }
            Tile::Airplane => vec![Item::new(Id::Tile(tile), r, Role::Toggle, tile.name(), if self.snap.airplane { "On" } else { "Off" })],
            Tile::Screenshot => vec![Item::new(Id::Tile(tile), r, Role::Button, tile.name(), "Print Screen")],
            Tile::DarkMode => vec![Item::new(Id::Tile(tile), r, Role::Toggle, tile.name(), if self.snap.dark { "On" } else { "Off" })],
            Tile::Bluetooth => {
                let more = s.px(MORE_W);
                let main = Rect::new(r.left, r.top, r.right - more, r.bottom);
                let arrow = Rect::new(r.right - more, r.top, r.right, r.bottom);
                vec![
                    Item::new(Id::Tile(tile), main, Role::Toggle, tile.name(), self.bluetooth_state()).disabled(self.bluetooth_change.is_some()),
                    Item::new(Id::More(tile), arrow, Role::Button, "Bluetooth devices", ""),
                ]
            }
        }
    }

    /// The volume: mute, the slider, (the way to the Sound page). Returns
    /// the bottom.
    fn volume_row(&self, items: &mut Vec<Item<Id>>, left: i32, right: i32, y: i32, row: VolumeRow) -> i32 {
        let s = self.scale;
        let h = s.px(ROW_H);
        let (volume, muted) = (self.snap.volume, self.snap.muted);
        items.push(Item::new(Id::Mute, Rect::sized(left, y, h, h), Role::Toggle, "Mute", if muted { "On" } else { "Off" }));
        let more = if row == VolumeRow::WithMore { h + s.px(4) } else { 0 };
        let percent_w = panel::width("100 %", true, TEXT, s) + s.px(8);
        let slider = Rect::new(left + h + s.px(12), y, right - more - percent_w - s.px(8), y + h);
        let state = if muted { format!("{}, muted", sound::percent(volume)) } else { sound::percent(volume) };
        items.push(Item::new(Id::Volume, slider, Role::Slider, "Volume", state));
        if row == VolumeRow::WithMore {
            items.push(Item::new(Id::SoundMore, Rect::sized(right - h, y, h, h), Role::Button, "Sound output and settings", ""));
        }
        y + h
    }

    /// A link on its own line. Returns the bottom.
    pub(super) fn link(&self, items: &mut Vec<Item<Id>>, left: i32, y: i32, section: Section, label: &str) -> i32 {
        let h = self.scale.px(28);
        items.push(Item::new(Id::Link(section), Rect::sized(left, y, panel::link_width(label, self.scale), h), Role::Link, label, ""));
        y + h
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    /// What using `id` does (a click, Space or Enter).
    pub fn activate(&mut self, id: Id, now: std::time::Instant) -> Outcome {
        match id {
            Id::Tile(Tile::Bluetooth) | Id::BluetoothSwitch => {
                if self.bluetooth_change.is_some() || !self.snap.bluetooth.present {
                    return Outcome::Nothing;
                }
                let want = !self.snap.bluetooth.powered;
                self.bluetooth_change = Some(Change { want, since: now });
                self.bluetooth_failed = None;
                Outcome::Bluetooth(Request::Power(want))
            }
            Id::Tile(Tile::Airplane) => Outcome::Airplane(!self.snap.airplane),
            Id::Tile(Tile::Screenshot) => Outcome::Screenshot,
            Id::Tile(Tile::DarkMode) => Outcome::DarkMode(!self.snap.dark),
            Id::Tile(Tile::Wifi) => self.wifi_switch(now),
            Id::Net(part) => self.net_activate(part, now),
            Id::Tile(tile) | Id::More(tile) => match tile.page() {
                Some(view) => {
                    self.go(view);
                    Outcome::Redraw
                }
                None => Outcome::Nothing,
            },
            Id::SoundMore => {
                self.go(View::Sound);
                Outcome::Redraw
            }
            Id::Back => {
                self.go(View::Main);
                Outcome::Redraw
            }
            Id::Mute => Outcome::Volume { volume: self.snap.volume, muted: !self.snap.muted },
            Id::Volume | Id::Text(_) => Outcome::Nothing,
            Id::Bt(part) => self.bt_activate(part, now),
            Id::Link(section) => Outcome::Settings(section),
            Id::AllSettings => Outcome::AllSettings,
            Id::Clock(part) => self.clock_activate(part, Mods::default()),
            Id::Layout(hkl) => Outcome::Layout(hkl),
        }
    }

    /// A press of the left button at (x, y), in the panel.
    pub fn press(&mut self, x: i32, y: i32, now: std::time::Instant) -> Outcome {
        self.press_with(x, y, Mods::default(), now)
    }

    /// A press of the left button at (x, y) with `mods` held (Shift+click
    /// on a day chooses a range).
    pub fn press_with(&mut self, x: i32, y: i32, mods: Mods, now: std::time::Instant) -> Outcome {
        let items = self.items();
        let Some(id) = panel::hit(&items, x, y) else {
            return Outcome::Nothing;
        };
        self.focus = Focus { id: Some(id), ring: false };
        if id == Id::Volume {
            self.dragging = true;
            let slider = items.iter().find(|i| i.id == id).expect("hit").rect;
            return Outcome::Volume { volume: whole(panel::level_at(slider, x)), muted: self.snap.muted };
        }
        let enabled = items.iter().find(|i| i.id == id).is_some_and(|i| i.enabled);
        if !enabled {
            return Outcome::Nothing;
        }
        if let Id::Clock(part) = id {
            return self.clock_activate(part, mods);
        }
        self.activate(id, now)
    }

    /// The pointer moved to `x` with the knob held.
    pub fn drag(&mut self, x: i32) -> Option<Outcome> {
        if !self.dragging {
            return None;
        }
        let slider = self.items().into_iter().find(|i| i.id == Id::Volume)?.rect;
        Some(Outcome::Volume { volume: whole(panel::level_at(slider, x)), muted: self.snap.muted })
    }

    /// The pointer is at (x, y): what is under it. Returns whether that
    /// changed.
    pub fn hover(&mut self, x: i32, y: i32) -> bool {
        let hot = if self.rect.contains(x, y) { panel::hit(&self.items(), x, y) } else { None };
        core::mem::replace(&mut self.hot, hot) != hot
    }

    /// Whether (x, y) is on the volume (the wheel turns it there).
    pub fn over_volume(&self, x: i32, y: i32) -> bool {
        self.items().iter().any(|i| matches!(i.id, Id::Volume | Id::Mute) && i.rect.contains(x, y))
    }

    /// A key.
    pub fn key(&mut self, key: Key, mods: Mods, now: std::time::Instant) -> Outcome {
        if let Some(outcome) = self.bt_key(key, mods) {
            return outcome;
        }
        if self.view == View::Clock {
            if let Some(outcome) = self.clock_key(key, mods) {
                return outcome;
            }
        }
        if self.view == View::Network {
            if let Some(outcome) = self.net_key(key, mods, now) {
                return outcome;
            }
        }
        let items = self.items();
        let outcome = self.panel_key(&items, key, mods, now);
        if self.view == View::Clock {
            self.clock_follow_focus();
        }
        outcome
    }

    fn panel_key(&mut self, items: &[Item<Id>], key: Key, mods: Mods, now: std::time::Instant) -> Outcome {
        match panel::key(items, &mut self.focus, key, mods) {
            KeyAct::Nothing => Outcome::Nothing,
            KeyAct::Moved => Outcome::Redraw,
            KeyAct::Close => Outcome::Close,
            KeyAct::Back if !matches!(self.view, View::Main | View::Clock | View::Keyboard) => {
                self.go(View::Main);
                Outcome::Redraw
            }
            KeyAct::Back => Outcome::Nothing,
            KeyAct::Activate(id) => self.activate(id, now),
            KeyAct::Step(_, steps) => Outcome::Volume { volume: whole(self.snap.volume + steps as f32 * STEP), muted: self.snap.muted },
            KeyAct::Set(_, level) => Outcome::Volume { volume: level, muted: self.snap.muted },
        }
    }

    /// What a screen reader says for the item with the keyboard.
    pub fn spoken(&self) -> Option<String> {
        let items = self.items();
        self.focus.item(&items).map(panel::describe)
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let s = self.scale;
        panel::frame(p, self.rect, s);
        let items = self.items();
        let focused = self.focus.ring.then(|| self.focus.id).flatten();
        if self.view == View::Keyboard {
            let height = crate::win32::user::face_height(s.text(16), true);
            panel::text(p, self.rect.left + s.px(PAD), self.rect.top + s.px(PAD) + (s.px(ROW_H) - height) / 2, self.view.title(), theme::text(), true, 16, s);
        }
        if !matches!(self.view, View::Main | View::Clock | View::Keyboard) {
            let back = items.iter().find(|i| i.id == Id::Back).map(|i| i.rect);
            let left = back.map_or(self.rect.left + s.px(PAD), |b| b.right + s.px(10));
            let top = back.map_or(self.rect.top + s.px(PAD), |b| b.top);
            let height = crate::win32::user::face_height(s.text(16), true);
            panel::text(p, left, top + (s.px(ROW_H) - height) / 2, self.view.title(), theme::text(), true, 16, s);
        }
        if self.view == View::Clock {
            // The line over the calendar.
            if let Some(title) = items.iter().find(|i| i.id == Id::Clock(clock::Part::Title)) {
                p.hline(self.rect.left + 1, self.rect.right - 1, title.rect.top - s.px(5), theme::border());
            }
        }
        if self.view == View::Main {
            // The line over the footer.
            if let Some(gear) = items.iter().find(|i| i.id == Id::AllSettings) {
                let y = gear.rect.top - (s.px(FOOTER_H) - gear.rect.height()) / 2 - s.px(1);
                p.hline(self.rect.left + 1, self.rect.right - 1, y, theme::border());
            }
        }
        for item in &items {
            self.paint_item(p, item);
        }
        if let Some(item) = items.iter().find(|i| Some(i.id) == focused) {
            panel::ring(p, item.rect, s);
        }
    }

    fn paint_item(&self, p: &mut Painter<'_>, item: &Item<Id>) {
        let s = self.scale;
        let r = item.rect;
        let hot = self.hot == Some(item.id);
        match item.id {
            Id::Tile(tile) => {
                let on = match tile {
                    Tile::Bluetooth => self.snap.bluetooth.powered && self.bluetooth_change.is_none(),
                    Tile::Wifi => self.wifi_on(),
                    Tile::Airplane => self.snap.airplane,
                    Tile::DarkMode => self.snap.dark,
                    Tile::Network | Tile::Screenshot => false,
                };
                // A tile with an arrow is drawn whole, the arrow a part of it.
                let whole_rect = match tile {
                    Tile::Bluetooth | Tile::Wifi => Rect::new(r.left, r.top, r.right + s.px(MORE_W), r.bottom),
                    _ => r,
                };
                panel::face(p, whole_rect, on, hot, s);
                if (self.bluetooth_change.is_some() && tile == Tile::Bluetooth) || (self.net.switch.is_some() && tile == Tile::Wifi) {
                    // Changing: outlined in the accent, not filled.
                    p.outline(whole_rect, theme::accent());
                }
                let size = s.px(16);
                let bitmap = match tile {
                    Tile::Network => icons::builtin(Builtin::Network),
                    Tile::Wifi => icons::network(net_panel_icon(&self.snap), true),
                    Tile::Bluetooth => icons::builtin(Builtin::Bluetooth),
                    Tile::Airplane => icons::builtin(Builtin::Airplane),
                    Tile::Screenshot => icons::builtin(Builtin::Picture),
                    Tile::DarkMode => icons::builtin(Builtin::Moon),
                };
                icons::draw(p, &bitmap, r.left + s.px(10), r.top + s.px(9), size, false);
                let (fg, dim) = if on { (theme::on_accent(), theme::on_accent()) } else { (theme::text(), theme::text_secondary()) };
                let max = r.width() - s.px(16);
                panel::text(p, r.left + s.px(10), r.top + s.px(30), &panel::fit(&item.name, max, true, TEXT, s), fg, true, TEXT, s);
                panel::text(p, r.left + s.px(10), r.top + s.px(46), &panel::fit(&item.state, max, false, TEXT, s), dim, false, TEXT, s);
                if tile == Tile::Network {
                    panel::chevron(p, Rect::new(r.right - s.px(MORE_W), r.top, r.right, r.bottom), Point::Right, dim, s);
                }
            }
            Id::More(tile) => {
                let on = match tile {
                    Tile::Bluetooth => self.snap.bluetooth.powered && self.bluetooth_change.is_none(),
                    Tile::Wifi => self.wifi_on(),
                    _ => false,
                };
                if hot {
                    theme::rounded(p, Rect::new(r.left + 1, r.top + 1, r.right - 1, r.bottom - 1), s.px(6), if on { theme::selection() } else { theme::menu_hot() });
                }
                p.vline(r.left, r.top + s.px(10), r.bottom - s.px(10), if on { theme::on_accent() } else { theme::border() });
                panel::chevron(p, r, Point::Right, if on { theme::on_accent() } else { theme::text() }, s);
            }
            Id::Mute => {
                panel::face(p, r, self.snap.muted, hot, s);
                let size = s.px(16);
                let icon = sound::tray_icon(self.snap.volume, self.snap.muted);
                icons::draw(p, &icons::builtin(icon), r.left + (r.width() - size) / 2, r.top + (r.height() - size) / 2, size, false);
            }
            Id::Volume => {
                panel::slider(p, r, self.snap.volume, self.snap.muted, s);
                let label = if self.snap.muted { "Muted".to_owned() } else { sound::percent(self.snap.volume) };
                let room = Rect::new(r.right + s.px(8), r.top, r.right + s.px(8) + panel::width("100 %", true, TEXT, s) + s.px(8), r.bottom);
                panel::text_in(p, room, room.left, &label, theme::text(), true, s);
            }
            Id::SoundMore | Id::Back => {
                if hot {
                    theme::rounded(p, r, s.px(6), theme::menu_hot());
                }
                panel::chevron(p, r, if item.id == Id::Back { Point::Left } else { Point::Right }, theme::text(), s);
            }
            Id::AllSettings => {
                if hot {
                    theme::rounded(p, r, s.px(6), theme::menu_hot());
                }
                let size = s.px(16);
                icons::draw(p, &icons::builtin(Builtin::Settings), r.left + (r.width() - size) / 2, r.top + (r.height() - size) / 2, size, false);
            }
            Id::BluetoothSwitch => {
                if hot {
                    theme::rounded(p, r, s.px(6), theme::menu_hot());
                }
                panel::text_in(p, r, r.left + s.px(4), "Bluetooth", theme::text(), true, s);
                let on = self.snap.bluetooth.powered && self.bluetooth_change.is_none();
                panel::switch(p, Rect::new(r.left, r.top, r.right - s.px(4), r.bottom), on, item.enabled, &item.state, s);
            }
            Id::Bt(part) => self.paint_bt(p, item, part),
            Id::Link(_) => panel::link(p, r, &item.name, hot, s),
            Id::Text(_) => self.paint_text(p, item),
            Id::Clock(part) => self.paint_clock_part(p, item, part),
            Id::Net(part) => self.paint_net(p, item, part),
            Id::Layout(hkl) => {
                let on = hkl == self.snap.layout;
                if hot && !on {
                    theme::rounded(p, r, s.px(6), theme::menu_hot());
                }
                super::layouts::paint_row(p, r, &self.snap.layouts, hkl, on, s);
            }
        }
    }

    fn paint_text(&self, p: &mut Painter<'_>, item: &Item<Id>) {
        let s = self.scale;
        let r = item.rect;
        match self.view {
            View::Network | View::Bluetooth if !item.state.is_empty() => {
                // A device or a card: its name, then its state.
                theme::rounded_box(p, r, s.px(6), theme::well(), theme::border());
                let room = r.width() - s.px(120);
                panel::text(p, r.left + s.px(10), r.top + s.px(5), &panel::fit(&item.name, room, true, TEXT, s), theme::text(), true, TEXT, s);
                panel::text(p, r.left + s.px(10), r.top + s.px(23), &panel::fit(&item.state, room + s.px(100), false, TEXT, s), theme::text_secondary(), false, TEXT, s);
            }
            View::Sound if item.name == "Output" => {
                panel::text(p, r.left, r.top, "Output: ", theme::text_secondary(), false, TEXT, s);
                let lead = panel::width("Output: ", false, TEXT, s);
                for (n, line) in panel::wrap(&item.state, r.width() - lead, TEXT, s).iter().enumerate() {
                    panel::text(p, r.left + lead, r.top + n as i32 * s.px(LINE_H), line, theme::text(), false, TEXT, s);
                }
            }
            _ => {
                let failed = self.bluetooth_failed.as_deref() == Some(item.name.as_str());
                let heading = item.name == "My devices";
                let color = if failed { theme::error() } else if heading { theme::text() } else { theme::text_secondary() };
                for (n, line) in panel::wrap(&item.name, r.width(), TEXT, s).iter().enumerate() {
                    panel::text(p, r.left, r.top + n as i32 * s.px(LINE_H), line, color, heading, TEXT, s);
                }
            }
        }
    }
}

/// What the Wi-Fi tile's icon shows: the network icon's state.
fn net_panel_icon(snap: &Snapshot) -> super::wlan::Shown {
    match super::wlan::shown(&[], &snap.net.wifi, &snap.net.connectivity, snap.airplane) {
        Some(shown) => shown,
        None => super::wlan::Shown::Disconnected,
    }
}

/// A volume to a whole percent, between none and full.
fn whole(volume: f32) -> f32 {
    ((volume.clamp(0.0, 1.0) * 100.0) + 0.5).floor() / 100.0
}

// ── Airplane mode ───────────────────────────────────────────────────────

/// Where the quick settings keep the user's choices, under the user's
/// key: `AirplaneMode` and `AirplaneBluetooth` (the radio was on when
/// airplane mode turned it off), and `Tiles` (their order).
pub const SAVED: &str = "Software\\OTW\\QuickSettings";

/// What turning airplane mode on or off asks of the radios, and whether
/// the Bluetooth radio is to be turned back on afterwards: on turns every
/// radio that is on off and remembers it; off turns back on those it
/// turned off.
pub fn airplane(on: bool, bluetooth: &Status, remembered: bool) -> (Vec<Request>, bool) {
    if !bluetooth.present {
        return (Vec::new(), if on { false } else { remembered });
    }
    if on {
        let was_on = bluetooth.powered;
        (if was_on { vec![Request::Power(false)] } else { Vec::new() }, was_on)
    } else {
        (if remembered && !bluetooth.powered { vec![Request::Power(true)] } else { Vec::new() }, false)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::platform::bluetooth::{Address, DeviceKind, DeviceStatus};
    use std::net::Ipv4Addr;

    const SCREEN: (i32, i32) = (1024, 768);
    const TASKBAR: i32 = 34;

    fn speaker() -> Rect {
        Rect::sized(900, SCREEN.1 - 25, 16, 16)
    }

    fn card(link: bool, address: bool) -> CardStatus {
        CardStatus { driver: "virtio-net".into(), link, address: address.then_some((Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() }
    }

    fn device(n: u8, name: &str, kind: DeviceKind, connected: bool) -> DeviceStatus {
        DeviceStatus { address: Address([n, 0, 0, 0, 0, 1]), name: name.into(), kind, paired: true, connected, ..DeviceStatus::default() }
    }

    fn adapter(powered: bool) -> Status {
        Status { present: true, adapter: "Intel".into(), powered, devices: vec![device(1, "Mouse", DeviceKind::Mouse, true), device(2, "Keyboard", DeviceKind::Keyboard, false)], ..Status::default() }
    }

    fn snap() -> Snapshot {
        Snapshot { bluetooth: adapter(true), cards: vec![card(true, true)], volume: 0.5, muted: false, output: Some("Intel HDA".into()), airplane: false, clock: clock::tests::clock_text(), net: NetSnap::default(), layouts: vec![crate::win32::kbdlayout::HKL_US, crate::win32::kbdlayout::POLISH.hkl(), crate::win32::kbdlayout::GERMAN.hkl()], layout: crate::win32::kbdlayout::HKL_US, dark: true }
    }

    #[test]
    fn the_keyboard_panel_lists_the_layouts_marks_the_one_on_and_leads_to_settings() {
        use crate::win32::kbdlayout::{GERMAN, HKL_US, POLISH};
        // Opened by the keyboard: the focus is on the layout that is on.
        let mut quick = Quick::open(View::Keyboard, Rect::sized(900, SCREEN.1 - 30, 40, 26), SCREEN, TASKBAR, Scale::NORMAL, snap(), DEFAULT_TILES.to_vec(), true);
        assert_eq!(quick.spoken().as_deref(), Some("US, English (United States), radio button, selected, 1 of 3"));
        assert_eq!(ids(&quick), vec![Id::Layout(HKL_US), Id::Layout(POLISH.hkl()), Id::Layout(GERMAN.hkl()), Id::Link(Section::Keyboard)]);
        key(&mut quick, Key::Down);
        assert_eq!(quick.spoken().as_deref(), Some("Polish (Programmers), Polish, radio button, not selected, 2 of 3"));
        assert_eq!(key(&mut quick, Key::Enter), Outcome::Layout(POLISH.hkl()));
        // Esc closes it; Backspace does not go to a page before it.
        assert_eq!(key(&mut quick, Key::Escape), Outcome::Close);
        assert_eq!(key(&mut quick, Key::Backspace), Outcome::Nothing);
        assert_eq!(quick.view, View::Keyboard);
        // A click on a layout picks it; the link goes to Settings.
        let (x, y) = center(rect_of(&quick, Id::Layout(GERMAN.hkl())));
        assert_eq!(quick.press(x, y, crate::shell::now()), Outcome::Layout(GERMAN.hkl()));
        let (x, y) = center(rect_of(&quick, Id::Link(Section::Keyboard)));
        assert_eq!(quick.press(x, y, crate::shell::now()), Outcome::Settings(Section::Keyboard));
        // Right-aligned to the indicator, above the taskbar.
        assert!(quick.rect.right <= 940 + panel::MARGIN && quick.rect.bottom <= SCREEN.1 - TASKBAR);
        // Painted: the one on in the selection colour.
        let mut surface = crate::win32::gfx::Surface::new(SCREEN.0, SCREEN.1, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        quick.paint(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None });
        let on = rect_of(&quick, Id::Layout(HKL_US));
        assert_eq!(surface.get(on.right - 4, on.top + on.height() / 2), Some(theme::selection()));
    }

    fn open(view: View, snap: Snapshot, keyboard: bool) -> Quick {
        Quick::open(view, speaker(), SCREEN, TASKBAR, Scale::NORMAL, snap, DEFAULT_TILES.to_vec(), keyboard)
    }

    fn ids(quick: &Quick) -> Vec<Id> {
        quick.items().iter().filter(|i| i.role.focusable()).map(|i| i.id).collect()
    }

    fn center(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    fn rect_of(quick: &Quick, id: Id) -> Rect {
        quick.items().into_iter().find(|i| i.id == id).unwrap_or_else(|| panic!("{id:?} shown")).rect
    }

    fn key(quick: &mut Quick, key: Key) -> Outcome {
        quick.key(key, Mods::default(), crate::shell::now())
    }

    #[test]
    fn the_quick_settings_show_the_tiles_the_computer_has_then_the_volume_then_settings() {
        let quick = open(View::Main, snap(), false);
        assert_eq!(
            ids(&quick),
            [Id::Tile(Tile::Network), Id::Tile(Tile::Bluetooth), Id::More(Tile::Bluetooth), Id::Tile(Tile::Airplane), Id::Tile(Tile::DarkMode), Id::Tile(Tile::Screenshot), Id::Mute, Id::Volume, Id::SoundMore, Id::AllSettings]
        );
        // No adapter: no Bluetooth tile, and no airplane mode (no radio).
        // A screenshot can always be taken.
        let quick = open(View::Main, Snapshot { bluetooth: Status::default(), ..snap() }, false);
        assert_eq!(ids(&quick), [Id::Tile(Tile::Network), Id::Tile(Tile::DarkMode), Id::Tile(Tile::Screenshot), Id::Mute, Id::Volume, Id::SoundMore, Id::AllSettings]);
        // Nothing at all: dark mode, a screenshot, the volume and settings.
        let quick = open(View::Main, Snapshot { bluetooth: Status::default(), cards: Vec::new(), ..snap() }, false);
        assert_eq!(ids(&quick), [Id::Tile(Tile::DarkMode), Id::Tile(Tile::Screenshot), Id::Mute, Id::Volume, Id::SoundMore, Id::AllSettings]);
        // The user's own order, and a tile left out.
        let quick = Quick::open(View::Main, speaker(), SCREEN, TASKBAR, Scale::NORMAL, snap(), tile_order(Some("airplane, Bluetooth,bogus")), false);
        assert_eq!(ids(&quick)[..3], [Id::Tile(Tile::Airplane), Id::Tile(Tile::Bluetooth), Id::More(Tile::Bluetooth)]);
        assert_eq!(tile_order(None), DEFAULT_TILES);
        assert_eq!(tile_order(Some(" ")), DEFAULT_TILES);
        assert_eq!(tile_order(Some("network,network")), [Tile::Network]);
    }

    #[test]
    fn each_item_has_a_name_and_a_state_in_words() {
        let quick = open(View::Main, snap(), false);
        let spoken: Vec<String> = quick.items().iter().map(panel::describe).collect();
        assert_eq!(
            spoken,
            [
                "Network, button, Connected",
                "Bluetooth, toggle button, On, 1 connected",
                "Bluetooth devices, button",
                "Airplane mode, toggle button, Off",
                "Dark mode, toggle button, On",
                "Screenshot, button, Print Screen",
                "Mute, toggle button, Off",
                "Volume, slider, 50 %",
                "Sound output and settings, button",
                "All settings, button",
            ]
        );
        let muted = open(View::Main, Snapshot { muted: true, airplane: true, bluetooth: adapter(false), cards: vec![card(false, false)], ..snap() }, false);
        let spoken: Vec<String> = muted.items().iter().map(panel::describe).collect();
        assert!(spoken.contains(&"Volume, slider, 50 %, muted".to_owned()), "{spoken:?}");
        assert!(spoken.contains(&"Mute, toggle button, On".to_owned()));
        assert!(spoken.contains(&"Airplane mode, toggle button, On".to_owned()));
        assert!(spoken.contains(&"Bluetooth, toggle button, Off".to_owned()));
        assert!(spoken.contains(&"Network, button, No cable".to_owned()));
    }

    #[test]
    fn the_bluetooth_tile_shows_the_radio_as_it_is_while_it_changes_and_says_when_it_does_not() {
        let start = crate::shell::now();
        let mut quick = open(View::Main, snap(), false);
        let tile = rect_of(&quick, Id::Tile(Tile::Bluetooth));
        let (x, y) = center(tile);
        assert_eq!(quick.press(x, y, start), Outcome::Bluetooth(Request::Power(false)));
        // Asked, not done: it says so, and cannot be pressed again.
        assert_eq!(quick.bluetooth_state(), "Turning off…");
        let item = quick.items().into_iter().find(|i| i.id == Id::Tile(Tile::Bluetooth)).unwrap();
        assert!(!item.enabled);
        assert_eq!(quick.press(x, y, start), Outcome::Nothing);
        // The adapter still says on: still changing.
        assert!(!quick.show(snap(), start + std::time::Duration::from_secs(1)));
        assert_eq!(quick.bluetooth_state(), "Turning off…");
        // It follows: the tile says what it is.
        assert!(quick.show(Snapshot { bluetooth: adapter(false), ..snap() }, start + std::time::Duration::from_secs(2)));
        assert_eq!(quick.bluetooth_state(), "Off");
        // Turned on, and the adapter never answers: after a while it says why.
        assert_eq!(quick.press(x, y, start), Outcome::Bluetooth(Request::Power(true)));
        assert_eq!(quick.bluetooth_state(), "Turning on…");
        assert!(!quick.tick(start + CHANGE_TIMEOUT / 2));
        assert!(quick.tick(start + CHANGE_TIMEOUT));
        assert_eq!(quick.bluetooth_state(), "Off", "never the wished-for state");
        assert!(quick.bluetooth_failed.as_deref().unwrap().starts_with("Bluetooth didn't turn on: the adapter isn't answering."));
        // The Bluetooth page shows why, in its own words.
        quick.go(View::Bluetooth);
        assert!(quick.items().iter().any(|i| i.role == Role::Text && i.name.starts_with("Bluetooth didn't turn on")));
        // Trying again clears it.
        let switch = rect_of(&quick, Id::BluetoothSwitch);
        assert_eq!(quick.press(switch.left + 4, switch.top + 4, start), Outcome::Bluetooth(Request::Power(true)));
        assert_eq!(quick.bluetooth_failed, None);
    }

    #[test]
    fn the_bluetooth_page_lists_the_paired_devices_and_disconnects_one() {
        use bt_panel::Part;
        let mut quick = open(View::Bluetooth, snap(), false);
        let items = quick.items();
        let texts: Vec<String> = items.iter().filter(|i| i.role == Role::Text).map(panel::describe).collect();
        assert_eq!(texts, ["My devices, text", "Mouse, text, Mouse, Connected", "Keyboard, text, Keyboard, Not connected"]);
        assert_eq!(
            ids(&quick),
            [Id::Back, Id::BluetoothSwitch, Id::Bt(Part::Toggle(0)), Id::Bt(Part::More(0)), Id::Bt(Part::Toggle(1)), Id::Bt(Part::More(1)), Id::Bt(Part::Search), Id::Link(Section::Bluetooth)]
        );
        let (x, y) = center(rect_of(&quick, Id::Bt(Part::Toggle(0))));
        assert_eq!(quick.press(x, y, crate::shell::now()), Outcome::Bluetooth(Request::Disconnect(Address([1, 0, 0, 0, 0, 1]))));
        let (x, y) = center(rect_of(&quick, Id::Link(Section::Bluetooth)));
        assert_eq!(quick.press(x, y, crate::shell::now()), Outcome::Settings(Section::Bluetooth));
        // Many devices: five, then how many more.
        let many: Vec<_> = (0..8).map(|n| device(n, &format!("Pad {n}"), DeviceKind::Gamepad, false)).collect();
        let quick = open(View::Bluetooth, Snapshot { bluetooth: Status { devices: many, ..adapter(true) }, ..snap() }, false);
        assert!(quick.items().iter().any(|i| i.name == "and 3 more in Bluetooth settings"));
        // Off, nothing paired: what to do.
        let quick = open(View::Bluetooth, Snapshot { bluetooth: Status { devices: Vec::new(), ..adapter(false) }, ..snap() }, false);
        assert!(quick.items().iter().any(|i| i.name == "Turn Bluetooth on to use your devices."));
    }

    #[test]
    fn the_network_and_sound_pages_say_what_there_is() {
        let quick = open(View::Network, Snapshot { cards: vec![card(true, true), card(false, false), card(true, false)], ..snap() }, false);
        let states: Vec<String> = quick.items().iter().filter(|i| i.role == Role::Text).map(panel::describe).collect();
        assert_eq!(states, ["Ethernet 1, text, Connected", "Ethernet 2, text, No cable", "Ethernet 3, text, Getting an address…"]);
        let quick = open(View::Network, Snapshot { cards: Vec::new(), ..snap() }, false);
        assert!(quick.items().iter().any(|i| i.name == "No network adapter was found."));
        let quick = open(View::Sound, snap(), false);
        assert_eq!(ids(&quick), [Id::Back, Id::Mute, Id::Volume, Id::Link(Section::Sound)]);
        assert!(quick.items().iter().any(|i| i.state == "Speakers on the Intel HDA sound card"));
    }

    #[test]
    fn the_volume_follows_the_slider_the_mute_button_and_the_keys() {
        let mut quick = open(View::Main, snap(), false);
        let slider = rect_of(&quick, Id::Volume);
        let now = crate::shell::now();
        assert_eq!(quick.press(slider.left + (slider.width() - 1) / 4, slider.top + 4, now), Outcome::Volume { volume: 0.25, muted: false });
        assert_eq!(quick.drag(slider.right + 50), Some(Outcome::Volume { volume: 1.0, muted: false }));
        quick.dragging = false;
        assert_eq!(quick.drag(slider.left), None, "let go");
        let (x, y) = center(rect_of(&quick, Id::Mute));
        assert_eq!(quick.press(x, y, now), Outcome::Volume { volume: 0.5, muted: true });
        assert!(quick.over_volume(x, y) && !quick.over_volume(quick.rect.left + 2, quick.rect.top + 2));
        // From the keyboard: to the slider, then the arrows and Home/End.
        quick.focus = Focus { id: Some(Id::Volume), ring: true };
        assert_eq!(key(&mut quick, Key::Right), Outcome::Volume { volume: 0.52, muted: false });
        assert_eq!(key(&mut quick, Key::PageDown), Outcome::Volume { volume: 0.4, muted: false });
        assert_eq!(key(&mut quick, Key::Home), Outcome::Volume { volume: 0.0, muted: false });
        quick.snap.volume = 0.99;
        assert_eq!(key(&mut quick, Key::PageUp), Outcome::Volume { volume: 1.0, muted: false });
    }

    #[test]
    fn opened_by_the_keyboard_the_focus_is_on_the_first_tile_and_the_keys_reach_everything() {
        // (The tiles of one row and one more.)
        let tiles = tile_order(Some("wifi,network,bluetooth,airplane,screenshot"));
        let mut quick = Quick::open(View::Main, speaker(), SCREEN, TASKBAR, Scale::NORMAL, snap(), tiles, true);
        assert_eq!(quick.focus, Focus { id: Some(Id::Tile(Tile::Network)), ring: true });
        assert_eq!(quick.spoken().as_deref(), Some("Network, button, Connected"));
        // Right along the tiles, Down to the volume, Down to settings.
        let mut seen = vec![quick.focus.id.unwrap()];
        for k in [Key::Right, Key::Right, Key::Right, Key::Down, Key::Down] {
            key(&mut quick, k);
            seen.push(quick.focus.id.unwrap());
        }
        assert_eq!(seen, [Id::Tile(Tile::Network), Id::Tile(Tile::Bluetooth), Id::More(Tile::Bluetooth), Id::Tile(Tile::Airplane), Id::SoundMore, Id::AllSettings]);
        // Tab goes round in reading order.
        let mut order = Vec::new();
        for _ in 0..8 {
            key(&mut quick, Key::Tab);
            order.push(quick.focus.id.unwrap());
        }
        assert_eq!(order[0], Id::Tile(Tile::Network), "round from the last");
        assert_eq!(order.len(), 8);
        // Enter on the Bluetooth arrow: its page, the focus on Back.
        quick.focus.id = Some(Id::More(Tile::Bluetooth));
        assert_eq!(key(&mut quick, Key::Enter), Outcome::Redraw);
        assert_eq!(quick.view, View::Bluetooth);
        assert_eq!(quick.focus, Focus { id: Some(Id::Back), ring: true });
        // Space on the switch asks the radio.
        key(&mut quick, Key::Tab);
        assert_eq!(key(&mut quick, Key::Char(' ')), Outcome::Bluetooth(Request::Power(false)));
        // Backspace: back, the focus on the arrow it came by.
        assert_eq!(key(&mut quick, Key::Backspace), Outcome::Redraw);
        assert_eq!(quick.view, View::Main);
        assert_eq!(quick.focus.id, Some(Id::More(Tile::Bluetooth)));
        // Enter on the network tile, then Enter on Back.
        quick.focus.id = Some(Id::Tile(Tile::Network));
        key(&mut quick, Key::Enter);
        assert_eq!(quick.view, View::Network);
        key(&mut quick, Key::Enter);
        assert_eq!((quick.view, quick.focus.id), (View::Main, Some(Id::Tile(Tile::Network))));
        // Escape closes, wherever the focus is.
        assert_eq!(key(&mut quick, Key::Escape), Outcome::Close);
        // Opened by a click: no ring until a key.
        let mut quick = open(View::Main, snap(), false);
        assert_eq!(quick.focus, Focus::default());
        key(&mut quick, Key::Down);
        assert_eq!(quick.focus, Focus { id: Some(Id::Tile(Tile::Network)), ring: true });
    }

    #[test]
    fn a_lone_tile_keeps_right_in_its_row_and_down_goes_to_the_volume() {
        // As in a VM with a cable and no Bluetooth: the network tile alone
        // (the screenshot tile left out).
        let mut quick = Quick::open(View::Main, speaker(), SCREEN, TASKBAR, Scale::NORMAL, Snapshot { bluetooth: Status::default(), ..snap() }, vec![Tile::Network], true);
        assert_eq!(quick.focus.id, Some(Id::Tile(Tile::Network)));
        key(&mut quick, Key::Right);
        assert_eq!(quick.focus.id, Some(Id::Tile(Tile::Network)), "nothing to its right");
        key(&mut quick, Key::Down);
        assert_eq!(quick.focus.id, Some(Id::Mute), "the volume row, in line");
        key(&mut quick, Key::Right);
        assert_eq!(quick.focus.id, Some(Id::Volume));
        key(&mut quick, Key::Down);
        assert_eq!(quick.focus.id, Some(Id::AllSettings));
    }

    #[test]
    fn airplane_mode_turns_the_radios_off_and_back_as_they_were() {
        let on = adapter(true);
        let off = adapter(false);
        assert_eq!(airplane(true, &on, false), (vec![Request::Power(false)], true));
        assert_eq!(airplane(false, &off, true), (vec![Request::Power(true)], false));
        // A radio that was off stays off afterwards.
        assert_eq!(airplane(true, &off, false), (Vec::new(), false));
        assert_eq!(airplane(false, &off, false), (Vec::new(), false));
        // Turned on by hand meanwhile: nothing to do.
        assert_eq!(airplane(false, &on, true), (Vec::new(), false));
        assert_eq!(airplane(true, &Status::default(), true), (Vec::new(), false));
        let mut quick = open(View::Main, snap(), false);
        let (x, y) = center(rect_of(&quick, Id::Tile(Tile::Airplane)));
        assert_eq!(quick.press(x, y, crate::shell::now()), Outcome::Airplane(true));
    }

    #[test]
    fn the_clock_panel_shows_the_time_and_date_and_leads_to_its_settings() {
        let mut quick = Quick::open(View::Clock, Rect::sized(960, SCREEN.1 - 30, 60, 26), SCREEN, TASKBAR, Scale::NORMAL, snap(), DEFAULT_TILES.to_vec(), true);
        let texts: Vec<String> = quick.items().iter().filter(|i| i.role == Role::Text).take(2).map(|i| i.name.clone()).collect();
        assert_eq!(texts, ["14:05:09", "Thursday, 17 December 2026"]);
        quick.focus.id = Some(Id::Link(Section::DateTime));
        assert_eq!(key(&mut quick, Key::Enter), Outcome::Settings(Section::DateTime));
        assert_eq!(key(&mut quick, Key::Backspace), Outcome::Nothing, "no page to go back from");
        assert!(quick.rect.right <= SCREEN.0 - 8);
    }

    #[test]
    fn every_page_fits_and_keeps_its_items_inside_at_every_scale_and_screen() {
        for scale in [Scale(100), Scale(125), Scale(150), Scale(200)] {
            for screen in [(640, 480), (800, 600), (1024, 768), (1920, 1080)] {
                for view in [View::Main, View::Bluetooth, View::Network, View::Sound, View::Clock, View::Keyboard] {
                    let anchor = Rect::sized(screen.0 - 80, screen.1 - 25, 16, 16);
                    let quick = Quick::open(view, anchor, screen, TASKBAR, scale, snap(), DEFAULT_TILES.to_vec(), true);
                    let r = quick.rect;
                    assert!(r.left >= 0 && r.right <= screen.0 && r.top >= 0 && r.bottom <= screen.1 - TASKBAR, "{scale:?} {screen:?} {view:?}: {r:?}");
                    let items = quick.items();
                    assert!(!items.is_empty());
                    for item in &items {
                        assert!(item.rect.left >= r.left && item.rect.right <= r.right && item.rect.top >= r.top && item.rect.bottom <= r.bottom, "{scale:?} {screen:?} {view:?}: {:?} outside {r:?}", item.id);
                    }
                    // Focusable items do not overlap.
                    for (i, a) in items.iter().enumerate().filter(|(_, a)| a.role.focusable()) {
                        for b in items[i + 1..].iter().filter(|b| b.role.focusable()) {
                            let overlap = a.rect.left < b.rect.right && b.rect.left < a.rect.right && a.rect.top < b.rect.bottom && b.rect.top < a.rect.bottom;
                            assert!(!overlap, "{scale:?} {view:?}: {:?} and {:?}", a.id, b.id);
                        }
                    }
                    // Painting stays on the screen.
                    let mut surface = crate::win32::gfx::Surface::new(screen.0, screen.1, 24);
                    let mut p = Painter { surface: &mut surface, clip: crate::win32::gfx::Region::from_rect(Rect::sized(0, 0, screen.0, screen.1)), ox: 0, oy: 0, mirror: None };
                    quick.paint(&mut p);
                }
            }
        }
        // At 150 % the panel is half as large again.
        let normal = open(View::Main, snap(), false).rect;
        let large = Quick::open(View::Main, speaker(), SCREEN, TASKBAR, Scale(150), snap(), DEFAULT_TILES.to_vec(), false).rect;
        assert_eq!(large.width(), normal.width() * 3 / 2);
        assert!((large.height() - normal.height() * 3 / 2).abs() <= 3, "{} {}", large.height(), normal.height());
    }

    #[test]
    fn a_page_that_grows_keeps_its_bottom_and_the_focus_stays_on_its_item() {
        let mut quick = open(View::Bluetooth, Snapshot { bluetooth: Status { devices: Vec::new(), ..adapter(true) }, ..snap() }, true);
        let bottom = quick.rect.bottom;
        let height = quick.rect.height();
        quick.focus.id = Some(Id::Link(Section::Bluetooth));
        assert!(quick.show(snap(), crate::shell::now()));
        assert_eq!(quick.rect.bottom, bottom);
        assert!(quick.rect.height() > height, "the devices take room");
        assert_eq!(quick.focus.id, Some(Id::Link(Section::Bluetooth)));
        // The device the focus was on goes: the focus goes to the first.
        quick.focus.id = Some(Id::Bt(bt_panel::Part::Toggle(0)));
        quick.show(Snapshot { bluetooth: Status { devices: Vec::new(), ..adapter(true) }, ..snap() }, crate::shell::now());
        assert_eq!(quick.focus.id, Some(Id::Back));
    }
}
