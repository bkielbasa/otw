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

use super::access_page::Switch;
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
pub use crate::win32::access::Settings as Access;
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
/// A tile's unpin mark, while editing.
const UNPIN: i32 = 18;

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
    /// The accessibility switches (#553).
    Accessibility,
    /// Who is using the microphone, and its mute (#501): the microphone
    /// icon's.
    Microphone,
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
            Self::Accessibility => "Accessibility",
            Self::Microphone => "Microphone",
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
    /// Night light (#551): the screen warmer.
    NightLight,
    /// The accessibility switches' page (#553): on the panel always.
    Accessibility,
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
            Self::NightLight => "nightlight",
            Self::Accessibility => "accessibility",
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
            Self::NightLight => "Night light",
            Self::Accessibility => "Accessibility",
        }
    }

    /// Whether the user may take it off the panel: every tile but
    /// Accessibility's, which stays where those who need it find it
    /// (#494, as Windows keeps it).
    pub fn removable(self) -> bool {
        self != Self::Accessibility
    }

    /// The page its arrow opens, if it has one.
    fn page(self) -> Option<View> {
        match self {
            Self::Wifi | Self::Network => Some(View::Network),
            Self::Bluetooth => Some(View::Bluetooth),
            Self::Accessibility => Some(View::Accessibility),
            Self::Airplane | Self::Screenshot | Self::DarkMode | Self::NightLight => None,
        }
    }
}

/// The tiles, in the order shown when the user chose none.
pub const DEFAULT_TILES: [Tile; 8] = [Tile::Wifi, Tile::Network, Tile::Bluetooth, Tile::Airplane, Tile::NightLight, Tile::DarkMode, Tile::Screenshot, Tile::Accessibility];

/// The tiles the user chose, in their order ("bluetooth,airplane"): names
/// it does not know are left out; nothing chosen gives the defaults. A
/// tile that may not be taken off (Accessibility) is there in any case,
/// last when the order kept does not have it (kept before it was one).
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
    for tile in DEFAULT_TILES {
        if !tile.removable() && !tiles.contains(&tile) {
            tiles.push(tile);
        }
    }
    tiles
}

/// The tiles as the user's profile keeps them ([`tile_order`] reads it
/// back): their keys, in order, between commas.
pub fn tiles_text(tiles: &[Tile]) -> String {
    tiles.iter().map(|t| t.key()).collect::<Vec<_>>().join(",")
}

/// The quick settings being edited (#555): the tiles in their new order
/// (those this computer lacks among them, kept where they were), and
/// whether the list of tiles to add is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editing {
    pub tiles: Vec<Tile>,
    pub adding: bool,
    /// The tile held by the pointer, being dragged.
    pub held: Option<Tile>,
}

impl Editing {
    /// The tiles that are not on the panel, of those this computer has
    /// (not one that is never taken off: [`tile_order`] puts it back).
    pub fn addable(&self, snap: &Snapshot) -> Vec<Tile> {
        let missing: Vec<Tile> = DEFAULT_TILES.iter().copied().filter(|t| t.removable() && !self.tiles.contains(t)).collect();
        snap.tiles(&missing)
    }

    /// Take `tile` off the panel (not one that may not be).
    pub fn unpin(&mut self, tile: Tile) -> bool {
        if !tile.removable() {
            return false;
        }
        let before = self.tiles.len();
        self.tiles.retain(|&t| t != tile);
        self.tiles.len() != before
    }

    /// Put `tile` on the panel, last.
    pub fn add(&mut self, tile: Tile) -> bool {
        if self.tiles.contains(&tile) {
            return false;
        }
        self.tiles.push(tile);
        true
    }

    /// Move `tile` to place `to` of the tiles `shown` (the ones on the
    /// panel, in order): the others keep their places among them.
    pub fn move_to(&mut self, shown: &[Tile], tile: Tile, to: usize) -> bool {
        let Some(from) = shown.iter().position(|&t| t == tile) else { return false };
        let to = to.min(shown.len().saturating_sub(1));
        if from == to {
            return false;
        }
        let mut order = shown.to_vec();
        order.remove(from);
        order.insert(to, tile);
        // The slots the shown tiles hold in the whole list, filled in the
        // new order.
        let slots: Vec<usize> = self.tiles.iter().enumerate().filter(|(_, t)| shown.contains(t)).map(|(i, _)| i).collect();
        for (slot, tile) in slots.into_iter().zip(order) {
            self.tiles[slot] = tile;
        }
        true
    }

    /// Move `tile` by `steps` places among `shown` (Ctrl+arrows: one
    /// left or right, a row up or down).
    pub fn shift(&mut self, shown: &[Tile], tile: Tile, steps: isize) -> bool {
        let Some(from) = shown.iter().position(|&t| t == tile) else { return false };
        let to = (from as isize + steps).clamp(0, shown.len() as isize - 1) as usize;
        self.move_to(shown, tile, to)
    }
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
    /// Where sound can play (#501): the outputs plugged in, in the order
    /// the drivers offered them, and the one playing.
    pub outputs: Vec<OutputSnap>,
    pub current_output: Option<String>,
    /// Plugging headphones in switches to them.
    pub auto_switch: bool,
    /// The microphone (the card's input), where there is one: its level
    /// and mute.
    pub mic: Option<(f32, bool)>,
    /// The programs recording now: (process id, name).
    pub recording: Vec<(u32, String)>,
    pub airplane: bool,
    pub clock: ClockText,
    /// Wi-Fi, the internet, the remembered networks (`net_panel`).
    pub net: NetSnap,
    /// The user's keyboard layouts (HKLs, in order) and the one on.
    pub layouts: Vec<u32>,
    pub layout: u32,
    /// The system's look is dark (#552).
    pub dark: bool,
    /// Night light is on (#551).
    pub night: bool,
    /// The accessibility settings (#553), as programs see them.
    pub access: Access,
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
                Tile::Screenshot | Tile::DarkMode | Tile::NightLight | Tile::Accessibility => true,
            })
            .collect()
    }
}

/// An output the user can choose (#501).
#[derive(Clone, Debug, PartialEq)]
pub struct OutputSnap {
    pub id: String,
    /// "Headphones (HD Audio)".
    pub label: String,
    pub kind: crate::audio::outputs::Kind,
}

/// The outputs plugged in, as the panel lists them.
pub fn output_snaps(outputs: &crate::audio::outputs::Outputs) -> Vec<OutputSnap> {
    outputs.present().into_iter().map(|o| OutputSnap { id: o.id.clone(), label: o.label(), kind: o.kind }).collect()
}

/// The picture of an output's kind.
pub fn output_icon(kind: crate::audio::outputs::Kind) -> Builtin {
    use crate::audio::outputs::Kind as Out;
    match kind {
        Out::Headphones | Out::Bluetooth => Builtin::Headphones,
        Out::Hdmi | Out::DisplayPort => Builtin::Display,
        Out::Speakers | Out::LineOut | Out::Usb => Builtin::Speaker,
    }
}

/// Who is using the microphone, in words: "firefox.exe is using your
/// microphone", "a and b are using...", "3 programs are using...".
pub fn recording_words(recording: &[(u32, String)]) -> Option<String> {
    Some(match recording {
        [] => return None,
        [(_, one)] => format!("{one} is using your microphone"),
        [(_, a), (_, b)] => format!("{a} and {b} are using your microphone"),
        many => format!("{} programs are using your microphone", many.len()),
    })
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
    /// Play through this output from now on (#501).
    Output(String),
    /// Whether plugging headphones in switches to them.
    AutoSwitch(bool),
    /// Set the microphone's level and mute.
    Mic { volume: f32, muted: bool },
    /// Bring this program (its process id) to the front.
    OpenProgram(u32),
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
    /// Keep these tiles, in this order, as the user's (#555).
    SaveTiles(Vec<Tile>),
    /// Turn night light on or off (#551).
    NightLight(bool),
    /// The accessibility settings, one switched (#553).
    Access(Access),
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
    /// An output on the Sound page (its index in `Snapshot::outputs`).
    Output(u8),
    /// "Switch to headphones when they're plugged in".
    AutoSwitch,
    /// The microphone's mute and slider.
    MicMute,
    MicVolume,
    /// A program using the microphone: bring it to the front (its index
    /// in `Snapshot::recording`).
    OpenProgram(u8),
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
    /// Edit the quick settings (#555): the footer's pencil.
    Edit,
    /// While editing: a tile's unpin mark, the footer's Add and Done,
    /// and a tile in the list to add.
    Unpin(Tile),
    Add,
    Done,
    AddTile(Tile),
    /// An accessibility switch (#553).
    Switch(Switch),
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
    /// (The microphone's, that is.)
    pub dragging_mic: bool,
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
    /// The tiles being edited (#555).
    pub editing: Option<Editing>,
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
            dragging_mic: false,
            snap,
            chosen,
            bluetooth_change: None,
            bluetooth_failed: None,
            read_at: None,
            calendar: Calendar::new(snap_today),
            bt: bt_panel::State::default(),
            net: NetUi { password: super::Edit::secret(), ..NetUi::default() },
            editing: None,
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
        self.dragging_mic = false;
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
            View::Accessibility => Some(Id::Tile(Tile::Accessibility)),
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
                let tiles = self.shown_tiles();
                let columns = 3;
                for (index, tile) in tiles.iter().enumerate() {
                    let r = self.slot_rect(left, right, y, index);
                    items.extend(self.tile_items(*tile, r));
                }
                if !tiles.is_empty() {
                    let rows = (tiles.len() as i32 + columns - 1) / columns;
                    y += rows * (s.px(TILE_H) + s.px(GAP)) - s.px(GAP) + s.px(16);
                }
                match &self.editing {
                    // The tiles to add, a row each.
                    Some(editing) if editing.adding => {
                        let addable = editing.addable(&self.snap);
                        let heading = if addable.is_empty() { "Every tile is on the panel." } else { "Add a tile:" };
                        text(&mut items, Rect::sized(left, y, right - left, line), heading.into(), String::new());
                        y += line + s.px(4);
                        for tile in addable {
                            items.push(Item::new(Id::AddTile(tile), Rect::sized(left, y, right - left, s.px(ROW_H)), Role::Button, format!("Add {}", tile.name()), ""));
                            y += s.px(ROW_H) + s.px(2);
                        }
                        y += s.px(14);
                    }
                    Some(_) => {}
                    None => y = self.volume_row(&mut items, left, right, y, VolumeRow::WithMore) + s.px(16),
                }
                // The footer: editing the tiles, the way to every setting
                // (while editing: Add and Done).
                let gear = s.px(ROW_H);
                y += s.px(1);
                let middle = y + (s.px(FOOTER_H) - gear) / 2;
                match &self.editing {
                    None => {
                        items.push(Item::new(Id::Edit, Rect::sized(right - 2 * gear - s.px(4), middle, gear, gear), Role::Button, "Edit quick settings", ""));
                        items.push(Item::new(Id::AllSettings, Rect::sized(right - gear, middle, gear, gear), Role::Button, "All settings", ""));
                    }
                    Some(editing) => {
                        let w = s.px(72);
                        let none = editing.addable(&self.snap).is_empty();
                        let state = if editing.adding { "open" } else { "" };
                        items.push(Item::new(Id::Add, Rect::sized(left, middle, w, gear), Role::Button, "Add", state).disabled(none && !editing.adding));
                        items.push(Item::new(Id::Done, Rect::sized(right - w, middle, w, gear), Role::Button, "Done", ""));
                    }
                }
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
                    View::Accessibility => y = self.access_page(&mut items, &mut text, left, right, y),
                    View::Sound => y = self.sound_page(&mut items, &mut text, left, right, y),
                    View::Microphone => y = self.microphone_page(&mut items, &mut text, left, right, y),
                    _ => unreachable!(),
                }
                (items, y + s.px(PAD) - rect.top)
            }
        }
    }

    /// A tile's items: the tile, and its arrow when it has a list. While
    /// editing: the tile whole, and its unpin mark at its top right.
    fn tile_items(&self, tile: Tile, r: Rect) -> Vec<Item<Id>> {
        let s = self.scale;
        if self.editing.is_some() {
            let mut items = vec![Item::new(Id::Tile(tile), r, Role::Button, tile.name(), "Ctrl+arrow keys move it")];
            if tile.removable() {
                let mark = s.px(UNPIN);
                items.push(Item::new(Id::Unpin(tile), Rect::sized(r.right - mark - s.px(2), r.top + s.px(2), mark, mark), Role::Button, format!("Unpin {}", tile.name()), ""));
            }
            return items;
        }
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
            Tile::NightLight => vec![Item::new(Id::Tile(tile), r, Role::Toggle, tile.name(), if self.snap.night { "On" } else { "Off" })],
            Tile::Accessibility => vec![Item::new(Id::Tile(tile), r, Role::Button, tile.name(), super::access_page::summary(&self.snap.access))],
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

    /// The tiles on the panel, in order: the user's (or those being
    /// edited) that this computer has.
    pub fn shown_tiles(&self) -> Vec<Tile> {
        match &self.editing {
            Some(editing) => self.snap.tiles(&editing.tiles),
            None => self.snap.tiles(&self.chosen),
        }
    }

    /// Where the `index`th tile goes, the tiles starting at `top` between
    /// `left` and `right`: three to a row.
    fn slot_rect(&self, left: i32, right: i32, top: i32, index: usize) -> Rect {
        let s = self.scale;
        let columns = 3;
        let tile_w = (right - left - (columns - 1) * s.px(GAP)) / columns;
        let (row, column) = ((index as i32) / columns, (index as i32) % columns);
        Rect::sized(left + column * (tile_w + s.px(GAP)), top + row * (s.px(TILE_H) + s.px(GAP)), tile_w, s.px(TILE_H))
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

    /// The Sound page (#501): where sound plays (each output plugged in,
    /// the one playing marked), the volume, whether headphones take the
    /// sound when plugged in, the microphone, and the way to each
    /// program's volume. Returns the bottom.
    fn sound_page(&self, items: &mut Vec<Item<Id>>, text: &mut impl FnMut(&mut Vec<Item<Id>>, Rect, String, String), left: i32, right: i32, mut y: i32) -> i32 {
        let s = self.scale;
        let line = s.px(LINE_H);
        text(items, Rect::sized(left, y, right - left, line), "Output".into(), String::new());
        y += line + s.px(4);
        let outputs = &self.snap.outputs;
        if outputs.is_empty() {
            let words = match &self.snap.output {
                Some(_) => "Nothing is plugged in to play through.",
                None => "No sound card: sound plays silently.",
            };
            let lines = panel::wrap(words, right - left, TEXT, s).len().max(1) as i32;
            text(items, Rect::sized(left, y, right - left, lines * line), words.into(), String::new());
            y += lines * line + s.px(12);
        }
        for (index, output) in outputs.iter().enumerate() {
            let on = self.snap.current_output.as_deref() == Some(output.id.as_str());
            let state = format!("{}, {} of {}", if on { "selected" } else { "not selected" }, index + 1, outputs.len());
            items.push(Item::new(Id::Output(index as u8), Rect::sized(left, y, right - left, s.px(LAYOUT_H)), Role::Radio, output.label.clone(), state));
            y += s.px(LAYOUT_H) + s.px(2);
        }
        if !outputs.is_empty() {
            y += s.px(10);
        }
        y = self.volume_row(items, left, right, y, VolumeRow::Plain) + s.px(12);
        if !outputs.is_empty() {
            let state = if self.snap.auto_switch { "On" } else { "Off" };
            items.push(Item::new(Id::AutoSwitch, Rect::sized(left, y, right - left, s.px(ROW_H)), Role::Toggle, "Switch to headphones when plugged in", state));
            y += s.px(ROW_H) + s.px(12);
        }
        if self.snap.mic.is_some() {
            text(items, Rect::sized(left, y, right - left, line), "Microphone".into(), String::new());
            y += line + s.px(4);
            y = self.mic_row(items, left, right, y) + s.px(16);
        }
        self.link(items, left, y, Section::Sound, "Volume mixer")
    }

    /// The microphone icon's page (#501): who is using it, each with a
    /// way to bring the program to the front, and its mute and level.
    fn microphone_page(&self, items: &mut Vec<Item<Id>>, text: &mut impl FnMut(&mut Vec<Item<Id>>, Rect, String, String), left: i32, right: i32, mut y: i32) -> i32 {
        let s = self.scale;
        let line = s.px(LINE_H);
        let words = recording_words(&self.snap.recording).unwrap_or_else(|| "No program is using your microphone.".into());
        let lines = panel::wrap(&words, right - left, TEXT, s).len().max(1) as i32;
        text(items, Rect::sized(left, y, right - left, lines * line), words, String::new());
        y += lines * line + s.px(8);
        for (index, (_, name)) in self.snap.recording.iter().enumerate() {
            items.push(Item::new(Id::OpenProgram(index as u8), Rect::sized(left, y, right - left, s.px(ROW_H)), Role::Button, format!("Open {name}"), ""));
            y += s.px(ROW_H) + s.px(2);
        }
        y += s.px(10);
        if self.snap.mic.is_some() {
            y = self.mic_row(items, left, right, y) + s.px(16);
        }
        self.link(items, left, y, Section::Sound, "Sound settings")
    }

    /// The microphone's mute and level. Returns the bottom.
    fn mic_row(&self, items: &mut Vec<Item<Id>>, left: i32, right: i32, y: i32) -> i32 {
        let s = self.scale;
        let h = s.px(ROW_H);
        let (volume, muted) = self.snap.mic.unwrap_or((1.0, false));
        items.push(Item::new(Id::MicMute, Rect::sized(left, y, h, h), Role::Toggle, "Mute the microphone", if muted { "On" } else { "Off" }));
        let percent_w = panel::width("100 %", true, TEXT, s) + s.px(8);
        let slider = Rect::new(left + h + s.px(12), y, right - percent_w - s.px(8), y + h);
        let state = if muted { format!("{}, muted", sound::percent(volume)) } else { sound::percent(volume) };
        items.push(Item::new(Id::MicVolume, slider, Role::Slider, "Microphone level", state));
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
        if let Some(outcome) = self.edit_activate(id) {
            return outcome;
        }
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
            Id::Tile(Tile::NightLight) => Outcome::NightLight(!self.snap.night),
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
            Id::Output(index) => match self.snap.outputs.get(index as usize) {
                Some(output) => Outcome::Output(output.id.clone()),
                None => Outcome::Nothing,
            },
            Id::AutoSwitch => Outcome::AutoSwitch(!self.snap.auto_switch),
            Id::MicMute => {
                let (volume, muted) = self.snap.mic.unwrap_or((1.0, false));
                Outcome::Mic { volume, muted: !muted }
            }
            Id::OpenProgram(index) => match self.snap.recording.get(index as usize) {
                Some(&(pid, _)) => Outcome::OpenProgram(pid),
                None => Outcome::Nothing,
            },
            Id::Volume | Id::MicVolume | Id::Text(_) => Outcome::Nothing,
            Id::Bt(part) => self.bt_activate(part, now),
            Id::Link(section) => Outcome::Settings(section),
            Id::AllSettings => Outcome::AllSettings,
            Id::Clock(part) => self.clock_activate(part, Mods::default()),
            Id::Layout(hkl) => Outcome::Layout(hkl),
            Id::Switch(switch) => Outcome::Access(switch.toggled(self.snap.access)),
            Id::Edit | Id::Unpin(_) | Id::Add | Id::Done | Id::AddTile(_) => Outcome::Nothing,
        }
    }

    // ── Editing the tiles (#555) ─────────────────────────────────────────

    /// Start editing the tiles: each gets its unpin mark, the footer Add
    /// and Done.
    pub fn edit(&mut self) {
        self.editing = Some(Editing { tiles: self.chosen.clone(), adding: false, held: None });
        self.relaid();
    }

    /// Stop editing, keeping nothing (Escape).
    pub fn cancel_edit(&mut self) {
        self.editing = None;
        self.relaid();
    }

    /// Laid out again after a change: the focus stays where it can.
    fn relaid(&mut self) {
        self.hot = None;
        self.place();
        let items = self.items();
        self.focus.settle(&items);
    }

    /// What using an item does while editing (None: not an editing item,
    /// or not editing).
    fn edit_activate(&mut self, id: Id) -> Option<Outcome> {
        if id == Id::Edit {
            self.edit();
            if self.focus.ring {
                self.focus.id = Some(Id::Done);
            }
            return Some(Outcome::Redraw);
        }
        let editing = self.editing.as_mut()?;
        Some(match id {
            Id::Unpin(tile) => {
                let shown = self.snap.tiles(&editing.tiles);
                let at = shown.iter().position(|&t| t == tile).unwrap_or(0);
                if !editing.unpin(tile) {
                    return Some(Outcome::Nothing);
                }
                // The keyboard goes on to the tile that took its place.
                let next = self.snap.tiles(&editing.tiles);
                self.relaid();
                if self.focus.ring {
                    self.focus.id = Some(next.get(at).or(next.last()).map_or(Id::Done, |&t| Id::Tile(t)));
                }
                Outcome::Redraw
            }
            Id::Add => {
                editing.adding = !editing.adding;
                let first = editing.addable(&self.snap).first().copied();
                self.relaid();
                if self.focus.ring && self.editing.as_ref().is_some_and(|e| e.adding) {
                    self.focus.id = Some(first.map_or(Id::Add, Id::AddTile));
                }
                Outcome::Redraw
            }
            Id::AddTile(tile) => {
                editing.add(tile);
                editing.adding = false;
                self.relaid();
                if self.focus.ring {
                    self.focus.id = Some(Id::Tile(tile));
                }
                Outcome::Redraw
            }
            Id::Done => {
                let tiles = editing.tiles.clone();
                self.editing = None;
                self.chosen = tiles.clone();
                self.relaid();
                if self.focus.ring {
                    self.focus.id = Some(Id::Edit);
                }
                Outcome::SaveTiles(tiles)
            }
            // A tile is not used while editing: it is moved.
            Id::Tile(_) => Outcome::Nothing,
            _ => return None,
        })
    }

    /// A key while editing: Ctrl+arrows move the focused tile, Delete
    /// unpins it, Escape stops editing (keeping nothing).
    fn edit_key(&mut self, key: Key, mods: Mods) -> Option<Outcome> {
        let editing = self.editing.as_mut()?;
        if key == Key::Escape {
            if editing.adding {
                editing.adding = false;
                self.relaid();
                if self.focus.ring {
                    self.focus.id = Some(Id::Add);
                }
            } else {
                self.cancel_edit();
                if self.focus.ring {
                    self.focus.id = Some(Id::Edit);
                }
            }
            return Some(Outcome::Redraw);
        }
        let Some(Id::Tile(tile)) = self.focus.id else { return None };
        let shown = self.snap.tiles(&editing.tiles);
        let steps = match key {
            Key::Left if mods.ctrl => -1,
            Key::Right if mods.ctrl => 1,
            Key::Up if mods.ctrl => -3,
            Key::Down if mods.ctrl => 3,
            Key::Delete => return Some(self.activate(Id::Unpin(tile), crate::shell::now())),
            _ => return None,
        };
        self.focus.ring = true;
        Some(if editing.shift(&shown, tile, steps) { Outcome::Redraw } else { Outcome::Nothing })
    }

    /// A press on a tile while editing: it is held, to be dragged.
    fn edit_press(&mut self, id: Id) -> bool {
        match (&mut self.editing, id) {
            (Some(editing), Id::Tile(tile)) => {
                editing.held = Some(tile);
                true
            }
            _ => false,
        }
    }

    /// The pointer moved to (x, y) with a tile held: the tile goes to the
    /// place under the pointer (the others make room). Returns whether
    /// the order changed.
    pub fn drag_tile(&mut self, x: i32, y: i32) -> bool {
        let Some(tile) = self.editing.as_ref().and_then(|e| e.held) else { return false };
        let shown = self.shown_tiles();
        let s = self.scale;
        let (left, right) = (self.rect.left + s.px(PAD), self.rect.right - s.px(PAD));
        let top = self.rect.top + s.px(PAD);
        let Some(to) = (0..shown.len()).find(|&i| self.slot_rect(left, right, top, i).contains(x, y)) else { return false };
        let editing = self.editing.as_mut().expect("editing");
        let moved = editing.move_to(&shown, tile, to);
        if moved {
            self.relaid();
        }
        moved
    }

    /// The button let go: the held tile stays where it is now.
    pub fn drop_tile(&mut self) -> bool {
        self.editing.as_mut().is_some_and(|e| e.held.take().is_some())
    }

    /// A press of the left button at (x, y), in the panel.
    pub fn press(&mut self, x: i32, y: i32, now: std::time::Instant) -> Outcome {
        self.press_with(x, y, Mods::default(), now)
    }

    /// A press of the left button at (x, y) with `mods` held (Shift+click
    /// on a day chooses a range).
    pub fn press_with(&mut self, x: i32, y: i32, mods: Mods, now: std::time::Instant) -> Outcome {
        let items = self.items();
        let Some(id) = hit(&items, x, y) else {
            return Outcome::Nothing;
        };
        self.focus = Focus { id: Some(id), ring: false };
        if id == Id::Volume {
            self.dragging = true;
            let slider = items.iter().find(|i| i.id == id).expect("hit").rect;
            return Outcome::Volume { volume: whole(panel::level_at(slider, x)), muted: self.snap.muted };
        }
        if id == Id::MicVolume {
            self.dragging_mic = true;
            let slider = items.iter().find(|i| i.id == id).expect("hit").rect;
            return self.mic_level(panel::level_at(slider, x));
        }
        let enabled = items.iter().find(|i| i.id == id).is_some_and(|i| i.enabled);
        if !enabled {
            return Outcome::Nothing;
        }
        if let Id::Clock(part) = id {
            return self.clock_activate(part, mods);
        }
        if self.edit_press(id) {
            return Outcome::Redraw;
        }
        self.activate(id, now)
    }

    /// The pointer moved to `x` with the knob held.
    pub fn drag(&mut self, x: i32) -> Option<Outcome> {
        if self.dragging_mic {
            let slider = self.items().into_iter().find(|i| i.id == Id::MicVolume)?.rect;
            return Some(self.mic_level(panel::level_at(slider, x)));
        }
        if !self.dragging {
            return None;
        }
        let slider = self.items().into_iter().find(|i| i.id == Id::Volume)?.rect;
        Some(Outcome::Volume { volume: whole(panel::level_at(slider, x)), muted: self.snap.muted })
    }

    /// The microphone at `level` (whole percents), its mute as it is.
    fn mic_level(&self, level: f32) -> Outcome {
        Outcome::Mic { volume: whole(level), muted: self.snap.mic.is_some_and(|(_, muted)| muted) }
    }

    /// The pointer is at (x, y): what is under it. Returns whether that
    /// changed.
    pub fn hover(&mut self, x: i32, y: i32) -> bool {
        let hot = if self.rect.contains(x, y) { hit(&self.items(), x, y) } else { None };
        core::mem::replace(&mut self.hot, hot) != hot
    }

    /// Whether (x, y) is on the volume (the wheel turns it there).
    pub fn over_volume(&self, x: i32, y: i32) -> bool {
        self.items().iter().any(|i| matches!(i.id, Id::Volume | Id::Mute) && i.rect.contains(x, y))
    }

    /// A key.
    pub fn key(&mut self, key: Key, mods: Mods, now: std::time::Instant) -> Outcome {
        if self.view == View::Main {
            if let Some(outcome) = self.edit_key(key, mods) {
                return outcome;
            }
        }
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
            KeyAct::Step(Id::MicVolume, steps) => self.mic_level(self.snap.mic.map_or(1.0, |(v, _)| v) + steps as f32 * STEP),
            KeyAct::Set(Id::MicVolume, level) => self.mic_level(level),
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
            if let Some(gear) = items.iter().find(|i| matches!(i.id, Id::AllSettings | Id::Done)) {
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
                    Tile::NightLight => self.snap.night,
                    Tile::Network | Tile::Screenshot | Tile::Accessibility => false,
                };
                // A tile with an arrow is drawn whole, the arrow a part of it
                // (while editing the item is the whole tile).
                let editing = self.editing.as_ref();
                let whole_rect = match tile {
                    Tile::Bluetooth | Tile::Wifi if editing.is_none() => Rect::new(r.left, r.top, r.right + s.px(MORE_W), r.bottom),
                    _ => r,
                };
                panel::face(p, whole_rect, on, hot, s);
                if editing.is_some_and(|e| e.held == Some(tile)) {
                    // Held by the pointer: outlined in the accent.
                    for n in 0..s.px(2).max(2) {
                        p.outline(whole_rect.inflate(-n, -n), theme::accent());
                    }
                }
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
                    Tile::NightLight => icons::builtin(Builtin::Sun),
                    Tile::Accessibility => icons::builtin(Builtin::Accessibility),
                };
                icons::draw(p, &bitmap, r.left + s.px(10), r.top + s.px(9), size, false);
                let (fg, dim) = if on { (theme::on_accent(), theme::on_accent()) } else { (theme::text(), theme::text_secondary()) };
                let max = r.width() - s.px(16);
                panel::text(p, r.left + s.px(10), r.top + s.px(30), &panel::fit(&item.name, max, true, TEXT, s), fg, true, TEXT, s);
                panel::text(p, r.left + s.px(10), r.top + s.px(46), &panel::fit(&item.state, max, false, TEXT, s), dim, false, TEXT, s);
                if matches!(tile, Tile::Network | Tile::Accessibility) {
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
            Id::Output(index) => {
                let on = self.snap.outputs.get(index as usize).is_some_and(|o| self.snap.current_output.as_deref() == Some(o.id.as_str()));
                if on {
                    // (Not colour alone: a bar at its left, its name bold.)
                    theme::rounded(p, r, s.px(6), theme::selection());
                    p.fill(Rect::new(r.left + s.px(3), r.top + s.px(10), r.left + s.px(6), r.bottom - s.px(10)), theme::on_accent());
                } else if hot {
                    theme::rounded(p, r, s.px(6), theme::menu_hot());
                }
                let size = s.px(16);
                if let Some(output) = self.snap.outputs.get(index as usize) {
                    icons::draw(p, &icons::builtin(output_icon(output.kind)), r.left + s.px(12), r.top + (r.height() - size) / 2, size, false);
                }
                let colour = if on { theme::on_accent() } else { theme::text() };
                let max = r.width() - s.px(44);
                panel::text_in(p, r, r.left + s.px(36), &panel::fit(&item.name, max, on, TEXT, s), colour, on, s);
            }
            Id::AutoSwitch => {
                if hot {
                    theme::rounded(p, r, s.px(6), theme::menu_hot());
                }
                let room = r.width() - s.px(60);
                panel::text_in(p, r, r.left + s.px(4), &panel::fit(&item.name, room, false, TEXT, s), theme::text(), false, s);
                panel::switch(p, Rect::new(r.left, r.top, r.right - s.px(4), r.bottom), self.snap.auto_switch, item.enabled, &item.state, s);
            }
            Id::MicMute => {
                let muted = self.snap.mic.is_some_and(|(_, m)| m);
                panel::face(p, r, muted, hot, s);
                let size = s.px(16);
                let icon = if muted { Builtin::MicrophoneMuted } else { Builtin::Microphone };
                icons::draw(p, &icons::builtin(icon), r.left + (r.width() - size) / 2, r.top + (r.height() - size) / 2, size, false);
            }
            Id::MicVolume => {
                let (volume, muted) = self.snap.mic.unwrap_or((1.0, false));
                panel::slider(p, r, volume, muted, s);
                let label = if muted { "Muted".to_owned() } else { sound::percent(volume) };
                let room = Rect::new(r.right + s.px(8), r.top, r.right + s.px(8) + panel::width("100 %", true, TEXT, s) + s.px(8), r.bottom);
                panel::text_in(p, room, room.left, &label, theme::text(), true, s);
            }
            Id::OpenProgram(_) => {
                theme::rounded_box(p, r, s.px(6), if hot { theme::menu_hot() } else { theme::raised() }, theme::border());
                panel::text_in(p, r, r.left + s.px(10), &panel::fit(&item.name, r.width() - s.px(20), false, TEXT, s), theme::text(), false, s);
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
            Id::Switch(switch) => {
                if hot {
                    theme::rounded(p, r, s.px(6), theme::menu_hot());
                }
                panel::text_in(p, r, r.left + s.px(4), switch.name(), theme::text(), true, s);
                panel::switch(p, Rect::new(r.left, r.top, r.right - s.px(4), r.bottom), switch.on(&self.snap.access), item.enabled, &item.state, s);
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
            Id::Unpin(_) => {
                // A round mark with a bar: take it off.
                theme::rounded_box(p, r, r.width() / 2, if hot { theme::menu_hot() } else { theme::surface() }, theme::text_secondary());
                let (cx, cy) = (r.left + r.width() / 2, r.top + r.height() / 2);
                let half = r.width() / 4;
                let thick = s.px(2).max(1);
                p.fill(Rect::new(cx - half, cy - thick / 2, cx + half + 1, cy - thick / 2 + thick), theme::text());
            }
            Id::Edit => {
                if hot {
                    theme::rounded(p, r, s.px(6), theme::menu_hot());
                }
                pencil(p, r, theme::text(), s);
            }
            Id::Add | Id::Done => {
                let default = item.id == Id::Done;
                if default {
                    theme::rounded(p, r, s.px(6), theme::accent_strong());
                } else {
                    theme::rounded_box(p, r, s.px(6), if hot { theme::menu_hot() } else { theme::raised() }, theme::border());
                }
                let label = if item.id == Id::Add { "+ Add" } else { "Done" };
                let colour = if !item.enabled { theme::text_disabled() } else if default { theme::on_accent() } else { theme::text() };
                let w = panel::width(label, default, TEXT, s);
                panel::text_in(p, r, r.left + (r.width() - w) / 2, label, colour, default, s);
            }
            Id::AddTile(tile) => {
                theme::rounded_box(p, r, s.px(6), if hot { theme::menu_hot() } else { theme::raised() }, theme::border());
                panel::text_in(p, r, r.left + s.px(10), tile.name(), theme::text(), false, s);
                let w = panel::width("+", true, TEXT, s);
                panel::text_in(p, r, r.right - s.px(10) - w, "+", theme::text(), true, s);
            }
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
            View::Sound if matches!(item.name.as_str(), "Output" | "Microphone") => {
                panel::text(p, r.left, r.top, &item.name, theme::text(), true, TEXT, s);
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

/// The item at (x, y): a tile's unpin mark (#555) over the tile under it.
fn hit(items: &[Item<Id>], x: i32, y: i32) -> Option<Id> {
    items.iter().find(|i| matches!(i.id, Id::Unpin(_)) && i.rect.contains(x, y)).map(|i| i.id).or_else(|| panel::hit(items, x, y))
}

/// A pencil (edit), drawn in lines, in the middle of `r`.
fn pencil(p: &mut Painter<'_>, r: Rect, colour: crate::win32::gfx::Rgb, s: Scale) {
    let size = s.px(12);
    let (x0, y0) = (r.left + (r.width() - size) / 2, r.top + (r.height() + size) / 2 - s.px(2));
    for i in 0..size {
        // The body, two pixels thick, up and to the right.
        p.pixel(x0 + i, y0 - i, colour);
        p.pixel(x0 + i + 1, y0 - i, colour);
        p.pixel(x0 + i, y0 - i - 1, colour);
    }
    // The line under it.
    p.hline(x0, x0 + size, y0 + s.px(2), colour);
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
        Snapshot { bluetooth: adapter(true), cards: vec![card(true, true)], volume: 0.5, muted: false, output: Some("Intel HDA".into()), outputs: Vec::new(), current_output: None, auto_switch: true, mic: None, recording: Vec::new(), airplane: false, clock: clock::tests::clock_text(), net: NetSnap::default(), layouts: vec![crate::win32::kbdlayout::HKL_US, crate::win32::kbdlayout::POLISH.hkl(), crate::win32::kbdlayout::GERMAN.hkl()], layout: crate::win32::kbdlayout::HKL_US, dark: true, night: false, access: Access::default() }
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
        quick.paint(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() });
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
            [Id::Tile(Tile::Network), Id::Tile(Tile::Bluetooth), Id::More(Tile::Bluetooth), Id::Tile(Tile::Airplane), Id::Tile(Tile::NightLight), Id::Tile(Tile::DarkMode), Id::Tile(Tile::Screenshot), Id::Tile(Tile::Accessibility), Id::Mute, Id::Volume, Id::SoundMore, Id::Edit, Id::AllSettings]
        );
        // No adapter: no Bluetooth tile, and no airplane mode (no radio).
        // A screenshot can always be taken.
        let quick = open(View::Main, Snapshot { bluetooth: Status::default(), ..snap() }, false);
        assert_eq!(ids(&quick), [Id::Tile(Tile::Network), Id::Tile(Tile::NightLight), Id::Tile(Tile::DarkMode), Id::Tile(Tile::Screenshot), Id::Tile(Tile::Accessibility), Id::Mute, Id::Volume, Id::SoundMore, Id::Edit, Id::AllSettings]);
        // Nothing at all: night light, dark mode, a screenshot, the volume
        // and settings.
        let quick = open(View::Main, Snapshot { bluetooth: Status::default(), cards: Vec::new(), ..snap() }, false);
        assert_eq!(ids(&quick), [Id::Tile(Tile::NightLight), Id::Tile(Tile::DarkMode), Id::Tile(Tile::Screenshot), Id::Tile(Tile::Accessibility), Id::Mute, Id::Volume, Id::SoundMore, Id::Edit, Id::AllSettings]);
        // The user's own order, and a tile left out.
        let quick = Quick::open(View::Main, speaker(), SCREEN, TASKBAR, Scale::NORMAL, snap(), tile_order(Some("airplane, Bluetooth,bogus")), false);
        assert_eq!(ids(&quick)[..3], [Id::Tile(Tile::Airplane), Id::Tile(Tile::Bluetooth), Id::More(Tile::Bluetooth)]);
        assert_eq!(tile_order(None), DEFAULT_TILES);
        assert_eq!(tile_order(Some(" ")), DEFAULT_TILES);
        assert_eq!(tile_order(Some("network,network")), [Tile::Network, Tile::Accessibility], "the tile that stays is there");
    }

    /// #555: the tiles' order and which are shown, as kept.
    #[test]
    fn the_tiles_are_kept_as_text_and_read_back() {
        let tiles = [Tile::Airplane, Tile::Wifi, Tile::DarkMode];
        assert_eq!(tiles_text(&tiles), "airplane,wifi,darkmode");
        assert_eq!(tile_order(Some(&tiles_text(&tiles))), [Tile::Airplane, Tile::Wifi, Tile::DarkMode, Tile::Accessibility], "the tile that stays, last");
        assert_eq!(tile_order(Some("accessibility,wifi")), [Tile::Accessibility, Tile::Wifi], "where the user put it");
        assert_eq!(tiles_text(&[]), "");
    }

    /// The tiles the editing tests start from: all but night light (and
    /// Accessibility, which has a test of its own).
    fn edited_tiles() -> Vec<Tile> {
        vec![Tile::Wifi, Tile::Network, Tile::Bluetooth, Tile::Airplane, Tile::DarkMode, Tile::Screenshot]
    }

    fn editing(tiles: &[Tile]) -> Editing {
        Editing { tiles: tiles.to_vec(), adding: false, held: None }
    }

    /// Moving among the tiles shown keeps the ones this computer lacks
    /// where they were.
    #[test]
    fn a_tile_moves_among_those_shown_and_the_hidden_ones_stay() {
        // Wi-Fi is not shown (no card): it keeps slot 0.
        let mut e = editing(&[Tile::Wifi, Tile::Network, Tile::Bluetooth, Tile::Airplane, Tile::Screenshot]);
        let shown = [Tile::Network, Tile::Bluetooth, Tile::Airplane, Tile::Screenshot];
        assert!(e.move_to(&shown, Tile::Screenshot, 0));
        assert_eq!(e.tiles, [Tile::Wifi, Tile::Screenshot, Tile::Network, Tile::Bluetooth, Tile::Airplane]);
        let shown = [Tile::Screenshot, Tile::Network, Tile::Bluetooth, Tile::Airplane];
        assert!(e.shift(&shown, Tile::Screenshot, 1));
        assert_eq!(e.tiles, [Tile::Wifi, Tile::Network, Tile::Screenshot, Tile::Bluetooth, Tile::Airplane]);
        let shown = [Tile::Network, Tile::Screenshot, Tile::Bluetooth, Tile::Airplane];
        assert!(e.shift(&shown, Tile::Network, 3), "a row down");
        assert_eq!(e.tiles, [Tile::Wifi, Tile::Screenshot, Tile::Bluetooth, Tile::Airplane, Tile::Network]);
        // Not past the ends.
        let shown = [Tile::Screenshot, Tile::Bluetooth, Tile::Airplane, Tile::Network];
        assert!(!e.shift(&shown, Tile::Screenshot, -1));
        assert!(!e.shift(&shown, Tile::Network, 3));
        assert!(e.unpin(Tile::Bluetooth) && !e.unpin(Tile::Bluetooth));
        assert!(e.add(Tile::Bluetooth) && !e.add(Tile::Bluetooth));
        assert_eq!(e.tiles.last(), Some(&Tile::Bluetooth), "added last");
        // What can be added: what the computer has and is not shown.
        let e = editing(&[Tile::Network, Tile::Screenshot]);
        assert_eq!(e.addable(&snap()), [Tile::Bluetooth, Tile::Airplane, Tile::NightLight, Tile::DarkMode]);
        assert_eq!(DEFAULT_TILES.iter().filter(|t| !t.removable()).collect::<Vec<_>>(), [&Tile::Accessibility], "the one kept on the panel");
    }

    /// #553 by the keyboard alone: the Accessibility tile opens its page,
    /// each switch is a switch that says its state, Space turns it,
    /// Backspace goes back to the tile; while editing the tile has no
    /// unpin mark and Delete leaves it.
    #[test]
    fn the_accessibility_tile_and_its_page_work_by_the_keyboard() {
        let mut quick = open(View::Main, snap(), true);
        quick.focus.id = Some(Id::Tile(Tile::Accessibility));
        assert_eq!(quick.spoken().as_deref(), Some("Accessibility, button, Off"));
        assert_eq!(key(&mut quick, Key::Enter), Outcome::Redraw);
        assert_eq!(quick.view, View::Accessibility);
        assert_eq!(
            ids(&quick),
            [Id::Back, Id::Switch(Switch::HighContrast), Id::Switch(Switch::StickyKeys), Id::Switch(Switch::ReduceMotion), Id::Switch(Switch::LongerNotices)]
        );
        key(&mut quick, Key::Down);
        assert_eq!(quick.spoken().as_deref(), Some("High contrast, switch, Off"));
        let on = match key(&mut quick, Key::Char(' ')) {
            Outcome::Access(access) => access,
            other => panic!("{other:?}"),
        };
        assert!(on.high_contrast_on() && !on.sticky_keys_on());
        // The shell reads the system again: the switch says so.
        quick.show(Snapshot { access: on, ..quick.snap.clone() }, crate::shell::now());
        assert_eq!(quick.spoken().as_deref(), Some("High contrast, switch, On"));
        key(&mut quick, Key::Down);
        assert_eq!(quick.spoken().as_deref(), Some("Sticky keys, switch, Off"));
        assert!(matches!(key(&mut quick, Key::Enter), Outcome::Access(a) if a.sticky_keys_on() && a.high_contrast_on()));
        // Each switch's line says what it does.
        let texts: Vec<String> = quick.items().into_iter().filter(|i| i.role == Role::Text).map(|i| i.name).collect();
        assert_eq!(texts.len(), 4);
        assert!(texts[1].starts_with("Shift, Ctrl, Alt and the Windows logo key stay pressed"));
        // Drawn: the switch's track in the accent.
        let mut surface = crate::win32::gfx::Surface::new(SCREEN.0, SCREEN.1, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        quick.paint(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() });
        let switch = rect_of(&quick, Id::Switch(Switch::HighContrast));
        assert_eq!(surface.get(switch.right - s_px(38), switch.top + switch.height() / 2), Some(theme::accent_strong()), "on");
        // Back to the tile.
        assert_eq!(key(&mut quick, Key::Backspace), Outcome::Redraw);
        assert_eq!((quick.view, quick.focus.id), (View::Main, Some(Id::Tile(Tile::Accessibility))));
        assert_eq!(quick.spoken().as_deref(), Some("Accessibility, button, High contrast"));
        // Editing: no unpin mark, Delete leaves it.
        quick.edit();
        assert!(!ids(&quick).contains(&Id::Unpin(Tile::Accessibility)));
        assert!(ids(&quick).contains(&Id::Unpin(Tile::Screenshot)));
        quick.focus = Focus { id: Some(Id::Tile(Tile::Accessibility)), ring: true };
        key(&mut quick, Key::Delete);
        assert!(quick.shown_tiles().contains(&Tile::Accessibility));
    }

    fn s_px(n: i32) -> i32 {
        Scale::NORMAL.px(n)
    }

    /// #555 by the keyboard alone: Edit, Ctrl+arrows, Delete, Add, Done.
    #[test]
    fn the_tiles_are_edited_by_the_keyboard_alone() {
        let mut quick = Quick::open(View::Main, speaker(), SCREEN, TASKBAR, Scale::NORMAL, snap(), edited_tiles(), true);
        let mods = Mods::default();
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        // Shift+Tab from the first tile: round to the gear, then the pencil.
        quick.key(Key::Tab, Mods { shift: true, ..mods }, crate::shell::now());
        quick.key(Key::Tab, Mods { shift: true, ..mods }, crate::shell::now());
        assert_eq!(quick.spoken().as_deref(), Some("Edit quick settings, button"));
        assert_eq!(key(&mut quick, Key::Enter), Outcome::Redraw);
        assert!(quick.editing.is_some());
        assert_eq!(quick.focus.id, Some(Id::Done));
        let shown = |q: &Quick| q.shown_tiles();
        assert_eq!(shown(&quick), [Tile::Network, Tile::Bluetooth, Tile::Airplane, Tile::DarkMode, Tile::Screenshot]);
        // Each tile has its unpin mark; the volume is not there.
        let ids = ids(&quick);
        assert!(ids.contains(&Id::Unpin(Tile::Network)) && ids.contains(&Id::Unpin(Tile::Screenshot)));
        assert!(!ids.contains(&Id::Volume) && !ids.contains(&Id::More(Tile::Bluetooth)));
        // To the first tile: Ctrl+Right moves it, the focus with it.
        quick.focus.id = Some(Id::Tile(Tile::Network));
        assert_eq!(quick.key(Key::Right, ctrl, crate::shell::now()), Outcome::Redraw);
        assert_eq!(shown(&quick), [Tile::Bluetooth, Tile::Network, Tile::Airplane, Tile::DarkMode, Tile::Screenshot]);
        assert_eq!(quick.focus.id, Some(Id::Tile(Tile::Network)));
        // Ctrl+Down: a row on.
        quick.key(Key::Down, ctrl, crate::shell::now());
        assert_eq!(shown(&quick), [Tile::Bluetooth, Tile::Airplane, Tile::DarkMode, Tile::Screenshot, Tile::Network]);
        // A plain arrow only moves the focus.
        quick.key(Key::Left, mods, crate::shell::now());
        assert_eq!(quick.focus.id, Some(Id::Tile(Tile::Screenshot)));
        // Delete unpins it; the focus goes to the tile in its place.
        assert_eq!(key(&mut quick, Key::Delete), Outcome::Redraw);
        assert_eq!(shown(&quick), [Tile::Bluetooth, Tile::Airplane, Tile::DarkMode, Tile::Network]);
        assert_eq!(quick.focus.id, Some(Id::Tile(Tile::Network)));
        // Add lists the tiles not shown; Down to the one, Enter puts it
        // back, last.
        quick.focus.id = Some(Id::Add);
        assert_eq!(quick.spoken().as_deref(), Some("Add, button"));
        key(&mut quick, Key::Enter);
        assert_eq!(quick.focus.id, Some(Id::AddTile(Tile::NightLight)), "the first of the list");
        key(&mut quick, Key::Down);
        assert_eq!(quick.spoken().as_deref(), Some("Add Screenshot, button"));
        key(&mut quick, Key::Enter);
        assert_eq!(shown(&quick), [Tile::Bluetooth, Tile::Airplane, Tile::DarkMode, Tile::Network, Tile::Screenshot]);
        assert_eq!(quick.focus.id, Some(Id::Tile(Tile::Screenshot)));
        // And the last one: nothing more to add, Add is unavailable.
        quick.focus.id = Some(Id::Add);
        key(&mut quick, Key::Enter);
        key(&mut quick, Key::Enter);
        let add = quick.items().into_iter().find(|i| i.id == Id::Add).unwrap();
        assert!(!add.enabled);
        // Done keeps it (Wi-Fi, not shown here, where it was).
        quick.focus.id = Some(Id::Done);
        let saved = key(&mut quick, Key::Enter);
        assert_eq!(saved, Outcome::SaveTiles(vec![Tile::Wifi, Tile::Bluetooth, Tile::Airplane, Tile::DarkMode, Tile::Network, Tile::Screenshot, Tile::NightLight]));
        assert!(quick.editing.is_none());
        assert_eq!(quick.focus.id, Some(Id::Edit));
        assert_eq!(quick.shown_tiles(), [Tile::Bluetooth, Tile::Airplane, Tile::DarkMode, Tile::Network, Tile::Screenshot, Tile::NightLight]);
        // Escape while editing: nothing kept.
        key(&mut quick, Key::Enter);
        quick.focus.id = Some(Id::Tile(Tile::Bluetooth));
        quick.key(Key::Right, ctrl, crate::shell::now());
        assert_eq!(key(&mut quick, Key::Escape), Outcome::Redraw);
        assert!(quick.editing.is_none());
        assert_eq!(quick.shown_tiles()[0], Tile::Bluetooth);
    }

    /// #555 with the mouse: the pencil, an unpin mark, a tile dragged to
    /// another place, Done.
    #[test]
    fn the_tiles_are_edited_with_the_mouse() {
        let mut quick = Quick::open(View::Main, speaker(), SCREEN, TASKBAR, Scale::NORMAL, snap(), edited_tiles(), false);
        let now = crate::shell::now();
        let (x, y) = center(rect_of(&quick, Id::Edit));
        assert_eq!(quick.press(x, y, now), Outcome::Redraw);
        assert!(quick.editing.is_some());
        let (x, y) = center(rect_of(&quick, Id::Unpin(Tile::Airplane)));
        quick.press(x, y, now);
        assert_eq!(quick.shown_tiles(), [Tile::Network, Tile::Bluetooth, Tile::DarkMode, Tile::Screenshot]);
        // Screenshot (the fourth) dragged onto the first place.
        let (x, y) = center(rect_of(&quick, Id::Tile(Tile::Screenshot)));
        assert_eq!(quick.press(x, y, now), Outcome::Redraw);
        assert_eq!(quick.editing.as_ref().unwrap().held, Some(Tile::Screenshot));
        let (x, y) = center(rect_of(&quick, Id::Tile(Tile::Bluetooth)));
        assert!(quick.drag_tile(x, y));
        assert_eq!(quick.shown_tiles(), [Tile::Network, Tile::Screenshot, Tile::Bluetooth, Tile::DarkMode]);
        let (x, y) = center(rect_of(&quick, Id::Tile(Tile::Network)));
        assert!(quick.drag_tile(x, y));
        assert!(!quick.drag_tile(x, y), "already there");
        assert!(quick.drop_tile());
        assert!(!quick.drag_tile(x + 200, y), "let go: nothing held");
        assert_eq!(quick.shown_tiles(), [Tile::Screenshot, Tile::Network, Tile::Bluetooth, Tile::DarkMode]);
        // A press on a tile while editing uses nothing.
        let (x, y) = center(rect_of(&quick, Id::Tile(Tile::Bluetooth)));
        assert_eq!(quick.press(x, y, now), Outcome::Redraw);
        quick.drop_tile();
        assert_eq!(quick.snap.bluetooth.powered, true);
        // Add, then the tile from its list, then Done.
        let (x, y) = center(rect_of(&quick, Id::Add));
        quick.press(x, y, now);
        let (x, y) = center(rect_of(&quick, Id::AddTile(Tile::Airplane)));
        quick.press(x, y, now);
        let (x, y) = center(rect_of(&quick, Id::Done));
        assert_eq!(quick.press(x, y, now), Outcome::SaveTiles(vec![Tile::Wifi, Tile::Screenshot, Tile::Network, Tile::Bluetooth, Tile::DarkMode, Tile::Airplane]));
        // Drawn while editing too, held or not (no panic, marks shown).
        let mut surface = crate::win32::gfx::Surface::new(SCREEN.0, SCREEN.1, 32);
        quick.edit();
        let (x, y) = center(rect_of(&quick, Id::Tile(Tile::Network)));
        quick.press(x, y, now);
        let clip = crate::win32::gfx::Region::from_rect(Rect::sized(0, 0, SCREEN.0, SCREEN.1));
        quick.paint(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() });
        let mark = rect_of(&quick, Id::Unpin(Tile::Network));
        assert_eq!(surface.get(mark.left + mark.width() / 2, mark.top + mark.height() / 2), Some(theme::text()), "the unpin mark's bar");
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
                "Night light, toggle button, Off",
                "Dark mode, toggle button, On",
                "Screenshot, button, Print Screen",
                "Accessibility, button, Off",
                "Mute, toggle button, Off",
                "Volume, slider, 50 %",
                "Sound output and settings, button",
                "Edit quick settings, button",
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
        // A card that offers no output (none plugged in): said so.
        let quick = open(View::Sound, snap(), false);
        assert_eq!(ids(&quick), [Id::Back, Id::Mute, Id::Volume, Id::Link(Section::Sound)]);
        assert!(quick.items().iter().any(|i| i.name == "Nothing is plugged in to play through."));
        let quick = open(View::Sound, Snapshot { output: None, ..snap() }, false);
        assert!(quick.items().iter().any(|i| i.name == "No sound card: sound plays silently."));
    }

    fn outputs_snap() -> Snapshot {
        use crate::audio::outputs::Kind as Out;
        let output = |id: &str, label: &str, kind| OutputSnap { id: id.into(), label: label.into(), kind };
        Snapshot {
            outputs: vec![output("hda:0:14", "Speakers (HD Audio)", Out::Speakers), output("hda:0:21", "Headphones (HD Audio)", Out::Headphones), output("hda:0:05", "HDMI (HD Audio)", Out::Hdmi)],
            current_output: Some("hda:0:21".into()),
            mic: Some((0.6, false)),
            ..snap()
        }
    }

    #[test]
    fn the_sound_page_lists_the_outputs_marks_the_one_playing_and_plays_through_the_one_chosen() {
        let mut quick = open(View::Sound, outputs_snap(), false);
        assert_eq!(
            ids(&quick),
            [Id::Back, Id::Output(0), Id::Output(1), Id::Output(2), Id::Mute, Id::Volume, Id::AutoSwitch, Id::MicMute, Id::MicVolume, Id::Link(Section::Sound)]
        );
        let spoken: Vec<String> = quick.items().iter().filter(|i| i.role.focusable()).map(panel::describe).collect();
        assert_eq!(
            spoken,
            [
                "Back to quick settings, back button",
                "Speakers (HD Audio), radio button, not selected, 1 of 3",
                "Headphones (HD Audio), radio button, selected, 2 of 3",
                "HDMI (HD Audio), radio button, not selected, 3 of 3",
                "Mute, toggle button, Off",
                "Volume, slider, 50 %",
                "Switch to headphones when plugged in, toggle button, On",
                "Mute the microphone, toggle button, Off",
                "Microphone level, slider, 60 %",
                "Volume mixer, link",
            ]
        );
        // A click on one: it plays there.
        let (x, y) = center(rect_of(&quick, Id::Output(2)));
        assert_eq!(quick.press(x, y, crate::shell::now()), Outcome::Output("hda:0:05".into()));
        // By the keyboard: Down to the speakers, Enter.
        quick.focus = Focus { id: Some(Id::Output(1)), ring: true };
        key(&mut quick, Key::Up);
        assert_eq!(quick.focus.id, Some(Id::Output(0)));
        assert_eq!(key(&mut quick, Key::Enter), Outcome::Output("hda:0:14".into()));
        // The rule for headphones, and the way to each program's volume.
        quick.focus = Focus { id: Some(Id::AutoSwitch), ring: true };
        assert_eq!(key(&mut quick, Key::Char(' ')), Outcome::AutoSwitch(false));
        quick.focus = Focus { id: Some(Id::Link(Section::Sound)), ring: true };
        assert_eq!(key(&mut quick, Key::Enter), Outcome::Settings(Section::Sound));
        // The panel's arrow by the volume leads here.
        let mut main = open(View::Main, outputs_snap(), true);
        main.focus = Focus { id: Some(Id::SoundMore), ring: true };
        key(&mut main, Key::Enter);
        assert_eq!(main.view, View::Sound);
    }

    #[test]
    fn the_microphone_mutes_with_a_click_and_its_level_follows_the_slider_and_keys() {
        let mut quick = open(View::Sound, outputs_snap(), false);
        let (x, y) = center(rect_of(&quick, Id::MicMute));
        assert_eq!(quick.press(x, y, crate::shell::now()), Outcome::Mic { volume: 0.6, muted: true });
        let slider = rect_of(&quick, Id::MicVolume);
        assert_eq!(quick.press(slider.left + (slider.width() - 1) / 4, slider.top + 4, crate::shell::now()), Outcome::Mic { volume: 0.25, muted: false });
        assert_eq!(quick.drag(slider.right + 40), Some(Outcome::Mic { volume: 1.0, muted: false }), "held: it follows");
        quick.dragging_mic = false;
        quick.focus = Focus { id: Some(Id::MicVolume), ring: true };
        assert_eq!(key(&mut quick, Key::Right), Outcome::Mic { volume: 0.62, muted: false });
        assert_eq!(key(&mut quick, Key::Home), Outcome::Mic { volume: 0.0, muted: false });
        // The master volume's keys stay the master's.
        quick.focus = Focus { id: Some(Id::Volume), ring: true };
        assert_eq!(key(&mut quick, Key::Right), Outcome::Volume { volume: 0.52, muted: false });
        // Muted: said so.
        let quick = open(View::Sound, Snapshot { mic: Some((0.6, true)), ..outputs_snap() }, false);
        assert!(quick.items().iter().any(|i| panel::describe(i) == "Microphone level, slider, 60 %, muted"));
        // No microphone: no row for it.
        let quick = open(View::Sound, Snapshot { mic: None, ..outputs_snap() }, false);
        assert!(!ids(&quick).contains(&Id::MicMute));
    }

    #[test]
    fn the_microphone_panel_names_who_records_and_opens_the_program() {
        let snap = Snapshot { recording: vec![(7, "firefox.exe".into()), (9, "SNDREC32.EXE".into())], ..outputs_snap() };
        let mut quick = open(View::Microphone, snap, true);
        assert!(quick.items().iter().any(|i| i.name == "firefox.exe and SNDREC32.EXE are using your microphone"));
        assert_eq!(ids(&quick), [Id::Back, Id::OpenProgram(0), Id::OpenProgram(1), Id::MicMute, Id::MicVolume, Id::Link(Section::Sound)]);
        assert_eq!(quick.spoken().as_deref(), Some("Back to quick settings, back button"));
        key(&mut quick, Key::Down);
        assert_eq!(quick.spoken().as_deref(), Some("Open firefox.exe, button"));
        assert_eq!(key(&mut quick, Key::Enter), Outcome::OpenProgram(7));
        let (x, y) = center(rect_of(&quick, Id::OpenProgram(1)));
        assert_eq!(quick.press(x, y, crate::shell::now()), Outcome::OpenProgram(9));
        let quick = open(View::Microphone, outputs_snap(), false);
        assert!(quick.items().iter().any(|i| i.name == "No program is using your microphone."));
        assert_eq!(recording_words(&[(1, "a".into()), (2, "b".into()), (3, "c".into())]).as_deref(), Some("3 programs are using your microphone"));
        assert_eq!(recording_words(&[]), None);
        assert_eq!([output_icon(crate::audio::outputs::Kind::Headphones), output_icon(crate::audio::outputs::Kind::DisplayPort)], [Builtin::Headphones, Builtin::Display]);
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
        let tiles = vec![Tile::Wifi, Tile::Network, Tile::Bluetooth, Tile::Airplane, Tile::Screenshot];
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
        assert_eq!(quick.focus.id, Some(Id::Edit), "the footer: the pencil, then the gear");
        key(&mut quick, Key::Right);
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
                for view in [View::Main, View::Bluetooth, View::Network, View::Sound, View::Clock, View::Keyboard, View::Microphone] {
                    let anchor = Rect::sized(screen.0 - 80, screen.1 - 25, 16, 16);
                    // (With three outputs, a microphone and two programs
                    // recording: the sound pages at their longest.)
                    let snap = Snapshot { recording: vec![(7, "firefox.exe".into()), (9, "SNDREC32.EXE".into())], ..outputs_snap() };
                    let quick = Quick::open(view, anchor, screen, TASKBAR, scale, snap, DEFAULT_TILES.to_vec(), true);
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
                    let mut p = Painter { surface: &mut surface, clip: crate::win32::gfx::Region::from_rect(Rect::sized(0, 0, screen.0, screen.1)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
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
