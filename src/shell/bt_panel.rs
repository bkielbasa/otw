//! The Bluetooth page of the notification area's panel (#496): what most
//! people do with Bluetooth, one click from the taskbar.
//!
//! - **The switch** (`quick`): the radio's real state, "Turning on…" while
//!   it changes, and why in plain words when it does not.
//! - **My devices:** the paired devices, the one used last first, each
//!   with its kind's icon, its name, its state (Connected, Connecting…,
//!   Not connected), its battery where it reports one (said low below
//!   15 %, not only coloured), one Connect/Disconnect button, and a "…"
//!   menu: Rename, Remove device, Properties in Settings.
//! - **Add a device:** searching starts at once, here; devices show as
//!   they are found, the strongest signal first, each with its kind and
//!   its name ("Unknown device" and its address while it has none); the
//!   paired ones are not repeated. The adapter stops after about half a
//!   minute, and the button says "Search again".
//! - **Pairing, here too:** the number to compare or to type in large
//!   digits, one line saying what to do ("Check that the mouse shows
//!   482 913, then press Pair"), and Pair and Cancel; then "Connected", or
//!   why it failed with "Try again".
//!
//! The panel asks the same [`Request`]s and reads the same [`Status`] as
//! Settings' Bluetooth page; what a device is called and its state in
//! words come from that page's module (`bluetooth`). What is only the
//! panel's (which menu is open, the name being typed, the pairing it
//! follows) is its [`State`].
//!
//! Also here: the notices when a device connects or disconnects by itself
//! ([`Watcher`]), which the user can turn off in Settings.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use super::bluetooth as bt;
use super::icons::{self, Builtin};
use super::panel::{self, Item, Role, TEXT};
use super::quick::{Id, Outcome, Quick, View};
use super::settings::Section;
use super::notice::{self, App, AppPrefs};
use super::updates;
use super::{Key, Mods, Shell};
use crate::platform::bluetooth::{Address, DeviceKind, DeviceStatus, Prompt, Request, Status};
use crate::win32::gfx::Rect;
use crate::win32::registry;
use crate::win32::security::Token;
use crate::win32::theme;
use crate::win32::user::Painter;

// Sizes at 100 %.
const DEVICE_H: i32 = 46;
const BUTTON_H: i32 = 26;
const LINE_H: i32 = 18;
const GAP: i32 = 6;
/// The large digits of a number to compare or type.
const DIGITS: i32 = 28;
/// Devices listed before "and N more".
const SHOWN: usize = 5;
/// The longest name one can type.
const NAME_MAX: usize = 48;

/// How long a pairing may go without a word from the device before the
/// panel says it did not answer.
pub const PAIR_TIMEOUT: Duration = Duration::from_secs(40);
/// A device changing within this long of the user's asking is their
/// doing, not news.
pub const ASKED_FOR: Duration = Duration::from_secs(20);

/// Where the user's Bluetooth choices are kept, under their key:
/// `Notices` (a DWORD, 1 when absent).
pub const SAVED: &str = "Software\\OTW\\Bluetooth";

/// The parts of the page (`Id::Bt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Text: a heading, a note, why something failed (the `n`th).
    Heading(u8),
    Note(u8),
    Error(u8),
    /// The paired device shown `n`th: its row, its Connect/Disconnect,
    /// its "…".
    Device(usize),
    Toggle(usize),
    More(usize),
    /// The "…" menu.
    Rename,
    Remove,
    Properties,
    /// Renaming: the name, Save, Cancel.
    Name,
    SaveName,
    CancelName,
    /// Removing: yes, no.
    ConfirmRemove,
    CancelRemove,
    /// Add a device, Stop, Search again.
    Search,
    /// The device found shown `n`th: pairs it.
    Found(usize),
    /// Pairing: the number, large; the answers.
    Digits,
    Pair,
    Cancel,
    TryAgain,
    Done,
}

/// A pairing the panel follows.
#[derive(Clone, Debug, PartialEq)]
pub struct Pairing {
    pub device: DeviceStatus,
    /// When it started, or last heard from the device.
    pub since: Instant,
    pub step: Step,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Asked: connecting, or waiting for the device.
    Connecting,
    /// Paired: `connected` too (or only paired, a device OTW cannot use).
    Done { connected: bool },
    /// It failed, and why.
    Failed(String),
}

/// What only the panel knows of its Bluetooth page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The paired device whose "…" menu is open.
    pub menu: Option<Address>,
    /// The device being renamed, and the name so far.
    pub renaming: Option<(Address, String)>,
    /// The device asked about removing.
    pub removing: Option<Address>,
    /// The user searched here (the button says "Search again" after).
    pub searched: bool,
    pub pairing: Option<Pairing>,
}

impl State {
    /// The panel went to `view`: off this page, what was open for a
    /// device closes (a pairing goes on).
    pub fn left(&mut self, view: View) {
        if view != View::Bluetooth {
            self.menu = None;
            self.renaming = None;
            self.removing = None;
        }
    }
}

/// What the pairing box says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    /// The number, grouped ("482 913").
    pub digits: Option<String>,
    pub line: String,
    pub failed: bool,
    pub buttons: Vec<Part>,
}

/// "the mouse", or its name: how a sentence names a device.
pub fn called(name: &str, kind: DeviceKind) -> String {
    if !name.trim().is_empty() {
        return name.to_string();
    }
    match kind {
        DeviceKind::Keyboard | DeviceKind::Combo => "the keyboard",
        DeviceKind::Mouse => "the mouse",
        DeviceKind::Gamepad => "the controller",
        DeviceKind::Audio => "the headphones",
        DeviceKind::Phone => "the phone",
        DeviceKind::Computer => "the computer",
        DeviceKind::Other => "the device",
    }
    .into()
}

/// The first letter in capitals (a sentence starting with "the mouse").
fn capital(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A found device's signal in words.
pub fn signal(rssi: Option<i8>) -> Option<&'static str> {
    Some(match rssi? {
        -60.. => "strong signal",
        -75..=-61 => "good signal",
        _ => "weak signal",
    })
}

/// A paired device's state in words: "Mouse, Connected, Battery 80 %".
pub fn paired_state(device: &DeviceStatus) -> String {
    let state = match (device.connected, device.connecting) {
        (true, _) => "Connected",
        (false, true) => "Connecting…",
        (false, false) => "Not connected",
    };
    let mut text = format!("{}, {state}", device.kind.label());
    if let Some(battery) = bt::battery_text(device) {
        text = format!("{text}, {battery}");
    }
    text
}

/// A found device's state in words: "Mouse, strong signal", or that OTW
/// cannot use it yet.
pub fn found_state(device: &DeviceStatus) -> String {
    if !device.kind.supported() {
        return format!("{}, OTW can't use these yet", device.kind.label());
    }
    match signal(device.rssi) {
        Some(signal) => format!("{}, {signal}", device.kind.label()),
        None => device.kind.label().into(),
    }
}

impl Quick {
    fn bt_status(&self) -> &Status {
        &self.snap.bluetooth
    }

    /// The paired devices as listed.
    pub fn bt_paired(&self) -> Vec<DeviceStatus> {
        bt::paired(self.bt_status())
    }

    /// The devices found as listed (not the one being paired: its box
    /// shows it).
    pub fn bt_found(&self) -> Vec<DeviceStatus> {
        let pairing = self.bt.pairing.as_ref().map(|p| p.device.address);
        bt::found(self.bt_status()).into_iter().filter(|d| Some(d.address) != pairing && !d.connected).collect()
    }

    /// The pairing box, when a pairing waits for the user or the panel
    /// follows one.
    pub fn bt_card(&self) -> Option<Card> {
        let status = self.bt_status();
        if let Some(prompt) = &status.prompt {
            let address = prompt.address();
            let kind = status.devices.iter().find(|d| d.address == address).map(|d| d.kind).or(self.bt.pairing.as_ref().map(|p| p.device.kind)).unwrap_or_default();
            let (name, passkey) = match prompt {
                Prompt::Confirm { name, passkey, .. } | Prompt::Type { name, passkey, .. } => (name.clone(), Some(*passkey)),
                Prompt::Accept { name, .. } => (name.clone(), None),
            };
            let who = called(&name, kind);
            let title_name = if name.trim().is_empty() { kind_name(kind, address) } else { name.clone() };
            let digits = passkey.map(bt::passkey_grouped);
            let (line, buttons) = match prompt {
                Prompt::Confirm { .. } => (format!("Check that {who} shows {}, then press Pair.", digits.clone().unwrap_or_default()), vec![Part::Pair, Part::Cancel]),
                Prompt::Type { passkey, .. } => (format!("Type {} on {who}, then press Enter on it.", bt::passkey_text(*passkey)), vec![Part::Cancel]),
                Prompt::Accept { .. } => (format!("{} has no screen to show a number. Pair with it?", capital(&who)), vec![Part::Pair, Part::Cancel]),
            };
            return Some(Card { title: format!("Pairing with {title_name}"), digits, line, failed: false, buttons });
        }
        let pairing = self.bt.pairing.as_ref()?;
        let device = &pairing.device;
        let name = bt::device_name(device);
        let who = called(&device.name, device.kind);
        Some(match &pairing.step {
            Step::Connecting => Card {
                title: format!("Pairing with {name}"),
                digits: None,
                line: format!("Connecting… Make sure {who} is in pairing mode."),
                failed: false,
                buttons: vec![Part::Cancel],
            },
            Step::Done { connected: true } => Card { title: "Connected".into(), digits: None, line: format!("{name} is paired and ready to use."), failed: false, buttons: vec![Part::Done] },
            Step::Done { connected: false } => Card { title: "Paired".into(), digits: None, line: format!("{name} is paired."), failed: false, buttons: vec![Part::Done] },
            Step::Failed(why) => Card { title: format!("Couldn't pair with {name}"), digits: None, line: why.clone(), failed: true, buttons: vec![Part::TryAgain, Part::Cancel] },
        })
    }

    /// Lay the page out from `y`. Returns the bottom.
    pub(super) fn bluetooth_page(&self, items: &mut Vec<Item<Id>>, text: &mut impl FnMut(&mut Vec<Item<Id>>, Rect, String, String), left: i32, right: i32, y: i32) -> i32 {
        let s = self.scale;
        let line = s.px(LINE_H);
        let status = self.bt_status();
        if !status.present {
            text(items, Rect::sized(left, y, right - left, line), "No Bluetooth adapter was found.".into(), String::new());
            return self.link(items, left, y + line + s.px(12), Section::Bluetooth, "Bluetooth settings");
        }
        // The panel is at most as tall as the room above the taskbar (its
        // header and padding above this page, its padding below): fewer
        // devices found, then fewer paired, until the page with its way to
        // Settings fits.
        let room = y - s.px(56) + self.screen.1 - self.taskbar - 2 * s.px(panel::MARGIN) - s.px(12);
        let (mut paired, mut found) = (SHOWN, SHOWN);
        loop {
            let mut page = Vec::new();
            let bottom = self.bt_page_items(&mut page, left, right, y, paired, found);
            if bottom <= room || (paired == 0 && found == 0) {
                items.extend(page);
                return bottom;
            }
            if found > 0 {
                found -= 1;
            } else {
                paired -= 1;
            }
        }
    }

    /// The page with at most `paired` of the paired devices and `found`
    /// of those found. Returns the bottom.
    fn bt_page_items(&self, items: &mut Vec<Item<Id>>, left: i32, right: i32, mut y: i32, paired_max: usize, found_max: usize) -> i32 {
        let s = self.scale;
        let status = self.bt_status();
        let mut lines = Lines::default();
        let switch_state = self.bluetooth_state();
        items.push(Item::new(Id::BluetoothSwitch, Rect::sized(left, y, right - left, s.px(36)), Role::Switch, "Bluetooth", switch_state).disabled(self.bluetooth_change.is_some()));
        y += s.px(36) + s.px(8);
        let card = self.bt_card();
        // What happened (not what the pairing box says already).
        let message = match (&self.bluetooth_failed, &status.message) {
            (Some(failed), _) => Some((failed.clone(), true)),
            (None, Some(message)) if card.is_none() => Some((message.clone(), status.failed.is_some())),
            _ => None,
        };
        if let Some((message, failed)) = message {
            y = lines.wrapped(self, items, if failed { Style::Error } else { Style::Note }, &message, left, right, y) + s.px(8);
        }
        if let Some(card) = &card {
            y = self.bt_card_items(items, &mut lines, card, left, right, y) + s.px(12);
        }
        // My devices.
        y = lines.one(self, items, Style::Heading, "My devices", left, right, y);
        let paired = self.bt_paired();
        if paired.is_empty() {
            let hint = if status.powered { "No devices yet: add one below." } else { "Turn Bluetooth on to use your devices." };
            y = lines.wrapped(self, items, Style::Note, hint, left, right, y) + s.px(4);
        }
        let shown = paired.len().min(paired_max);
        for (index, device) in paired.iter().take(shown).enumerate() {
            y = self.bt_device_items(items, &mut lines, index, device, left, right, y);
        }
        if paired.len() > shown {
            y = lines.one(self, items, Style::Note, &format!("and {} more in Bluetooth settings", paired.len() - shown), left, right, y);
        }
        // Add a device (while a pairing's box shows, it is that).
        if status.powered && card.is_none() {
            y += s.px(8);
            y = self.bt_add_items(items, &mut lines, left, right, y, found_max);
        }
        self.link(items, left, y + s.px(8), Section::Bluetooth, "More Bluetooth settings")
    }

    /// A row of buttons from `left`, going on below when one does not fit.
    /// Returns the bottom.
    fn bt_buttons(&self, items: &mut Vec<Item<Id>>, parts: &[(Part, String, bool)], left: i32, right: i32, y: i32) -> i32 {
        let s = self.scale;
        let h = s.px(BUTTON_H);
        let (mut x, mut y) = (left, y);
        for (part, name, enabled) in parts {
            let w = (panel::width(&self.bt_label(*part), false, TEXT, s) + s.px(20)).min(right - left);
            if x > left && x + w > right {
                x = left;
                y += h + s.px(GAP);
            }
            items.push(Item::new(Id::Bt(*part), Rect::sized(x, y, w, h), Role::Button, name.clone(), "").disabled(!enabled));
            x += w + s.px(GAP);
        }
        y + h
    }

    fn bt_card_items(&self, items: &mut Vec<Item<Id>>, lines: &mut Lines, card: &Card, left: i32, right: i32, y: i32) -> i32 {
        let s = self.scale;
        let (inner_left, inner_right) = (left + s.px(10), right - s.px(10));
        let (top, start) = (y, items.len());
        let mut y = y + s.px(10);
        y = lines.wrapped(self, items, Style::Heading, &card.title, inner_left, inner_right, y);
        if let Some(digits) = &card.digits {
            let h = s.px(DIGITS + 10);
            items.push(Item::new(Id::Bt(Part::Digits), Rect::sized(inner_left, y, inner_right - inner_left, h), Role::Text, digits.clone(), ""));
            y += h;
        }
        y = lines.wrapped(self, items, if card.failed { Style::Error } else { Style::Note }, &card.line, inner_left, inner_right, y) + s.px(8);
        let buttons: Vec<(Part, String, bool)> = card.buttons.iter().map(|&p| (p, self.bt_label(p), true)).collect();
        y = self.bt_buttons(items, &buttons, inner_left, inner_right, y) + s.px(10);
        // The box behind it all (drawn first: it is the first item of it).
 items.insert(start, Item::new(Id::Bt(Part::Note(u8::MAX)), Rect::new(left, top, right, y), Role::Text, "", ""));
        y
    }

    fn bt_device_items(&self, items: &mut Vec<Item<Id>>, lines: &mut Lines, index: usize, device: &DeviceStatus, left: i32, right: i32, mut y: i32) -> i32 {
        let s = self.scale;
        let powered = self.bt_status().powered;
        let name = bt::device_name(device);
        let height = if device.battery.is_some() { DEVICE_H + 16 } else { DEVICE_H };
        let row = Rect::sized(left, y, right - left, s.px(height));
        items.push(Item::new(Id::Bt(Part::Device(index)), row, Role::Text, name.clone(), paired_state(device)));
        let h = s.px(BUTTON_H);
        let more = Rect::sized(row.right - s.px(8) - h, row.top + (row.height() - h) / 2, h, h);
        let label = self.bt_label(Part::Toggle(index));
        let w = panel::width(&label, false, TEXT, s) + s.px(20);
        let toggle = Rect::sized(more.left - s.px(GAP) - w, more.top, w, h);
        let action = if device.connected { "Disconnect" } else { "Connect" };
        items.push(Item::new(Id::Bt(Part::Toggle(index)), toggle, Role::Button, format!("{action} {name}"), "").disabled(!powered || (device.connecting && !device.connected)));
        items.push(Item::new(Id::Bt(Part::More(index)), more, Role::Button, format!("More options for {name}"), if self.bt.menu == Some(device.address) { "open" } else { "" }));
        y += row.height() + s.px(4);
        if self.bt.menu == Some(device.address) {
            let parts = [(Part::Rename, format!("Rename {name}"), true), (Part::Remove, format!("Remove {name}"), true), (Part::Properties, "Properties in Settings".into(), true)];
            y = self.bt_buttons(items, &parts, left + s.px(34), right, y) + s.px(8);
        }
        if let Some((_, typed)) = self.bt.renaming.as_ref().filter(|(a, _)| *a == device.address) {
            let field = Rect::sized(left + s.px(34), y, right - left - s.px(34), h);
            items.push(Item::new(Id::Bt(Part::Name), field, Role::Edit, format!("New name for {name}"), typed.clone()));
            y += h + s.px(GAP);
            let parts = [(Part::SaveName, "Save the name".into(), !typed.trim().is_empty()), (Part::CancelName, "Cancel renaming".into(), true)];
            y = self.bt_buttons(items, &parts, left + s.px(34), right, y) + s.px(8);
        }
        if self.bt.removing == Some(device.address) {
            let text = format!("Remove {name}? To use it again you'll pair it again.");
            y = lines.wrapped(self, items, Style::Note, &text, left + s.px(34), right, y) + s.px(4);
            let parts = [(Part::ConfirmRemove, format!("Remove {name}"), true), (Part::CancelRemove, "Keep it".into(), true)];
            y = self.bt_buttons(items, &parts, left + s.px(34), right, y) + s.px(8);
        }
        y
    }

    fn bt_add_items(&self, items: &mut Vec<Item<Id>>, lines: &mut Lines, left: i32, right: i32, mut y: i32, found_max: usize) -> i32 {
        let s = self.scale;
        let status = self.bt_status();
        let busy = status.prompt.is_some() || self.bt.pairing.as_ref().is_some_and(|p| p.step == Step::Connecting);
        if !self.bt.searched {
            return self.bt_buttons(items, &[(Part::Search, "Add a device".into(), true)], left, right, y);
        }
        // The heading, the button at its right.
        let label = self.bt_label(Part::Search);
        let w = panel::width(&label, false, TEXT, s) + s.px(20);
        let h = s.px(BUTTON_H);
        items.push(Item::new(Id::Bt(Part::Heading(lines.next())), Rect::sized(left, y, right - left - w - s.px(GAP), h), Role::Text, "Add a device", ""));
        let name = if status.scanning { "Stop searching" } else { "Search again" };
        items.push(Item::new(Id::Bt(Part::Search), Rect::sized(right - w, y, w, h), Role::Button, name, ""));
        y += h + s.px(4);
        let found = self.bt_found();
        if status.scanning {
            y = lines.wrapped(self, items, Style::Note, "Searching… Put the device in pairing mode.", left, right, y) + s.px(4);
        } else if found.is_empty() {
            y = lines.wrapped(self, items, Style::Note, "Nothing found. Make sure the device is on and in pairing mode, then search again.", left, right, y) + s.px(4);
        }
        let shown = found.len().min(found_max);
        for (index, device) in found.iter().take(shown).enumerate() {
            let row = Rect::sized(left, y, right - left, s.px(DEVICE_H));
            let enabled = device.kind.supported() && !busy;
            items.push(Item::new(Id::Bt(Part::Found(index)), row, Role::Button, bt::device_name(device), found_state(device)).disabled(!enabled));
            y += row.height() + s.px(4);
        }
        if found.len() > shown {
            y = lines.one(self, items, Style::Note, &format!("and {} more", found.len() - shown), left, right, y);
        }
        y
    }

    /// What a button of the page says on it.
    pub fn bt_label(&self, part: Part) -> String {
        let status = self.bt_status();
        match part {
            Part::Toggle(index) => match self.bt_paired().get(index) {
                Some(d) if d.connected => "Disconnect",
                Some(d) if d.connecting => "Connecting…",
                _ => "Connect",
            },
            Part::More(_) => "…",
            Part::Rename => "Rename",
            Part::Remove => "Remove device",
            Part::Properties => "Properties",
            Part::SaveName => "Save",
            Part::CancelName | Part::CancelRemove | Part::Cancel => "Cancel",
            Part::ConfirmRemove => "Remove",
            Part::Search if !self.bt.searched => "Add a device",
            Part::Search if status.scanning => "Stop",
            Part::Search => "Search again",
            Part::Pair => "Pair",
            Part::TryAgain => "Try again",
            Part::Done => "Done",
            _ => "",
        }
        .into()
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    /// Lay out again after a change of what the page shows, the focus on
    /// `focus` (if shown), else kept where it can be.
    fn bt_relayout(&mut self, focus: Option<Part>) {
        self.place();
        let items = self.items();
        if let Some(part) = focus.filter(|p| items.iter().any(|i| i.id == Id::Bt(*p))) {
            self.focus.id = Some(Id::Bt(part));
        }
        self.focus.settle(&items);
    }

    /// What using a part of the page does.
    pub(super) fn bt_activate(&mut self, part: Part, now: Instant) -> Outcome {
        let status = self.bt_status().clone();
        let outcome = match part {
            Part::Toggle(index) => {
                let Some(device) = self.bt_paired().get(index).cloned() else { return Outcome::Nothing };
                if !status.powered {
                    return Outcome::Nothing;
                }
                if device.connected {
                    Outcome::Bluetooth(Request::Disconnect(device.address))
                } else if device.connecting {
                    Outcome::Nothing
                } else {
                    Outcome::Bluetooth(Request::Connect(device.address))
                }
            }
            Part::More(index) => {
                let Some(device) = self.bt_paired().get(index).cloned() else { return Outcome::Nothing };
                self.bt.menu = if self.bt.menu == Some(device.address) { None } else { Some(device.address) };
                self.bt.renaming = None;
                self.bt.removing = None;
                self.bt_relayout(self.bt.menu.map(|_| Part::Rename));
                return Outcome::Redraw;
            }
            Part::Rename => {
                let Some(address) = self.bt.menu.take() else { return Outcome::Nothing };
                let name = status.devices.iter().find(|d| d.address == address).map(|d| d.name.clone()).unwrap_or_default();
                self.bt.renaming = Some((address, name));
                self.focus.ring = true;
                self.bt_relayout(Some(Part::Name));
                return Outcome::Redraw;
            }
            Part::Remove => {
                self.bt.removing = self.bt.menu.take();
                self.bt_relayout(Some(Part::CancelRemove));
                return Outcome::Redraw;
            }
            Part::Properties => {
                self.bt.menu = None;
                Outcome::Settings(Section::Bluetooth)
            }
            Part::SaveName => {
                let Some((address, name)) = self.bt.renaming.take() else { return Outcome::Nothing };
                let index = self.bt_index(address);
                self.bt_relayout(index.map(Part::More));
                if name.trim().is_empty() {
                    return Outcome::Redraw;
                }
                Outcome::Bluetooth(Request::Rename { address, name: name.trim().to_string() })
            }
            Part::CancelName => {
                let index = self.bt.renaming.take().and_then(|(a, _)| self.bt_index(a));
                self.bt_relayout(index.map(Part::More));
                return Outcome::Redraw;
            }
            Part::ConfirmRemove => {
                let Some(address) = self.bt.removing.take() else { return Outcome::Nothing };
                self.bt_relayout(None);
                Outcome::Bluetooth(Request::Remove(address))
            }
            Part::CancelRemove => {
                let index = self.bt.removing.take().and_then(|a| self.bt_index(a));
                self.bt_relayout(index.map(Part::More));
                return Outcome::Redraw;
            }
            Part::Search => {
                if !status.powered {
                    return Outcome::Nothing;
                }
                if status.scanning && self.bt.searched {
                    Outcome::Bluetooth(Request::Scan(false))
                } else {
                    self.bt.searched = true;
                    self.bt_relayout(Some(Part::Search));
                    Outcome::Bluetooth(Request::Scan(true))
                }
            }
            Part::Found(index) => {
                let Some(device) = self.bt_found().get(index).cloned() else { return Outcome::Nothing };
                let busy = status.prompt.is_some() || self.bt.pairing.as_ref().is_some_and(|p| p.step == Step::Connecting);
                if !device.kind.supported() || !status.powered || busy {
                    return Outcome::Nothing;
                }
                self.bt.pairing = Some(Pairing { device: device.clone(), since: now, step: Step::Connecting });
                self.bt_relayout(Some(Part::Cancel));
                Outcome::Bluetooth(Request::Pair { address: device.address, le: device.le })
            }
            Part::Pair => Outcome::Bluetooth(Request::Answer(true)),
            Part::Cancel => {
                let pairing = self.bt.pairing.take();
                self.bt_relayout(Some(Part::Search));
                if status.prompt.is_some() {
                    Outcome::Bluetooth(Request::Answer(false))
                } else if let Some(Pairing { device, step: Step::Connecting, .. }) = pairing {
                    Outcome::Bluetooth(Request::Disconnect(device.address))
                } else {
                    return Outcome::Redraw;
                }
            }
            Part::TryAgain => {
                let Some(pairing) = self.bt.pairing.as_mut() else { return Outcome::Nothing };
                pairing.step = Step::Connecting;
                pairing.since = now;
                let (address, le) = (pairing.device.address, pairing.device.le);
                self.bt_relayout(Some(Part::Cancel));
                Outcome::Bluetooth(Request::Pair { address, le })
            }
            Part::Done => {
                self.bt.pairing = None;
                self.bt_relayout(Some(Part::Search));
                return Outcome::Redraw;
            }
            Part::Heading(_) | Part::Note(_) | Part::Error(_) | Part::Device(_) | Part::Name | Part::Digits => Outcome::Nothing,
        };
        outcome
    }

    /// Where a paired device is listed.
    fn bt_index(&self, address: Address) -> Option<usize> {
        self.bt_paired().iter().position(|d| d.address == address)
    }

    /// The adapter was read again: the pairing followed goes on (or ends),
    /// and what was open for a device that went closes. Returns whether
    /// the page changed.
    pub(super) fn bt_seen(&mut self, now: Instant) -> bool {
        let status = self.snap.bluetooth.clone();
        let mut changed = false;
        if !status.present {
            changed = self.bt != State::default();
            self.bt = State::default();
            return changed;
        }
        let paired = |a: &Address| status.devices.iter().any(|d| d.paired && d.address == *a);
        if self.bt.menu.is_some_and(|a| !paired(&a)) {
            self.bt.menu = None;
            changed = true;
        }
        if self.bt.renaming.as_ref().is_some_and(|(a, _)| !paired(a)) {
            self.bt.renaming = None;
            changed = true;
        }
        if self.bt.removing.is_some_and(|a| !paired(&a)) {
            self.bt.removing = None;
            changed = true;
        }
        if let Some(pairing) = self.bt.pairing.as_mut().filter(|p| p.step == Step::Connecting) {
            let address = pairing.device.address;
            let device = status.devices.iter().find(|d| d.address == address);
            if let Some(device) = device.filter(|d| !d.name.is_empty() && d.name != pairing.device.name) {
                pairing.device.name = device.name.clone();
            }
            if status.prompt.is_some() {
                // The device answered: the time runs from now.
                pairing.since = now;
            }
            let step = if status.failed == Some(address) {
                Some(Step::Failed(status.message.clone().unwrap_or_else(|| format!("{} didn't answer.", capital(&called(&pairing.device.name, pairing.device.kind))))))
            } else {
                match device {
                    Some(d) if d.paired && d.connected => Some(Step::Done { connected: true }),
                    Some(d) if d.paired && !d.connecting && status.prompt.is_none() => Some(Step::Done { connected: false }),
                    _ => None,
                }
            };
            if let Some(step) = step {
                pairing.step = step;
                changed = true;
            }
        }
        if changed {
            let focus = match self.bt.pairing.as_ref().map(|p| &p.step) {
                Some(Step::Done { .. }) => Some(Part::Done),
                Some(Step::Failed(_)) => Some(Part::TryAgain),
                _ => None,
            };
            self.bt_relayout(focus);
        }
        changed
    }

    /// Time passed: a pairing the device never answers fails. Returns
    /// whether the page changed.
    pub(super) fn bt_tick(&mut self, now: Instant) -> bool {
        let waiting = self.snap.bluetooth.prompt.is_none();
        let Some(pairing) = self.bt.pairing.as_mut().filter(|p| p.step == Step::Connecting && waiting && now.duration_since(p.since) >= PAIR_TIMEOUT) else {
            return false;
        };
        let who = capital(&called(&pairing.device.name, pairing.device.kind));
        pairing.step = Step::Failed(format!("{who} didn't answer. Make sure it is turned on, nearby and in pairing mode."));
        self.bt_relayout(Some(Part::TryAgain));
        true
    }

    /// A key on the page: typing a name; Esc closes an open menu before
    /// the panel. None: the panel's own keys.
    pub(super) fn bt_key(&mut self, key: Key, _mods: Mods) -> Option<Outcome> {
        if self.view != View::Bluetooth {
            return None;
        }
        if self.focus.id == Some(Id::Bt(Part::Name)) {
            let (_, typed) = self.bt.renaming.as_mut()?;
            self.focus.ring = true;
            return Some(match key {
                Key::Char(c) if !c.is_control() => {
                    if typed.chars().count() < NAME_MAX {
                        typed.push(c);
                    }
                    Outcome::Redraw
                }
                Key::Backspace => {
                    typed.pop();
                    Outcome::Redraw
                }
                Key::Enter => self.bt_activate(Part::SaveName, crate::shell::now()),
                Key::Escape => self.bt_activate(Part::CancelName, crate::shell::now()),
                _ => return None,
            });
        }
        if key == Key::Escape && (self.bt.menu.is_some() || self.bt.removing.is_some() || self.bt.renaming.is_some()) {
            let address = self.bt.menu.take().or(self.bt.removing.take()).or(self.bt.renaming.take().map(|(a, _)| a));
            let index = address.and_then(|a| self.bt_index(a));
            self.focus.ring = true;
            self.bt_relayout(index.map(Part::More));
            return Some(Outcome::Redraw);
        }
        None
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub(super) fn paint_bt(&self, p: &mut Painter<'_>, item: &Item<Id>, part: Part) {
        let s = self.scale;
        let r = item.rect;
        let hot = self.hot == Some(item.id);
        let line = s.px(LINE_H);
        match part {
            Part::Note(u8::MAX) => theme::rounded_box(p, r, s.px(8), theme::raised(), theme::accent_strong()),
            Part::Heading(_) => {
                for (n, text) in panel::wrap(&item.name, r.width(), TEXT, s).iter().enumerate() {
                    panel::text(p, r.left, r.top + n as i32 * line, text, theme::text(), true, TEXT, s);
                }
            }
            Part::Note(_) | Part::Error(_) => {
                let color = if matches!(part, Part::Error(_)) { theme::error() } else { theme::text_secondary() };
                for (n, text) in panel::wrap(&item.name, r.width(), TEXT, s).iter().enumerate() {
                    panel::text(p, r.left, r.top + n as i32 * line, text, color, false, TEXT, s);
                }
            }
            Part::Device(index) => {
                let device = self.bt_paired().get(index).cloned().unwrap_or_default();
                theme::rounded_box(p, r, s.px(6), theme::well(), theme::border());
                // Room up to its buttons (Connect or Disconnect, "…").
                let buttons = panel::width(&self.bt_label(Part::Toggle(index)), false, TEXT, s) + s.px(20 + GAP + BUTTON_H + 8 + 8);
                let state = match (device.connected, device.connecting) {
                    (true, _) => "Connected",
                    (false, true) => "Connecting…",
                    (false, false) => "Not connected",
                };
                let mut lines = vec![(state.to_string(), theme::text_secondary())];
                if let Some(battery) = bt::battery_text(&device) {
                    lines.push((battery, if bt::battery_low(&device) { theme::error() } else { theme::text_secondary() }));
                }
                self.paint_bt_device(p, r, &device, &item.name, &lines, buttons, true);
            }
            Part::Found(index) => {
                let device = self.bt_found().get(index).cloned().unwrap_or_default();
                let fill = if hot && item.enabled { theme::menu_hot() } else { theme::well() };
                theme::rounded_box(p, r, s.px(6), fill, theme::border());
                let pair = panel::width("Pair", true, TEXT, s) + s.px(20);
                self.paint_bt_device(p, r, &device, &item.name, &[(item.state.clone(), theme::text_secondary())], pair, item.enabled);
                if item.enabled {
                    let w = panel::width("Pair", true, TEXT, s);
                    panel::text_in(p, r, r.right - s.px(12) - w, "Pair", theme::accent(), true, s);
                }
            }
            Part::Digits => {
                let size = DIGITS;
                let w = panel::width(&item.name, true, size, s);
                let height = crate::win32::user::face_height(s.text(size), true);
                panel::text(p, r.left + (r.width() - w) / 2, r.top + (r.height() - height) / 2, &item.name, theme::text(), true, size, s);
            }
            Part::Name => {
                let focused = self.focus.id == Some(item.id);
                theme::rounded_box(p, r, s.px(4), theme::well(), if focused { theme::accent() } else { theme::border() });
                let room = r.width() - s.px(16);
                // The end of the name shows, where the caret is.
                let mut shown = item.state.clone();
                while panel::width(&shown, false, TEXT, s) > room && !shown.is_empty() {
                    shown.remove(0);
                }
                panel::text_in(p, r, r.left + s.px(6), &shown, theme::text(), false, s);
                if focused {
                    let x = r.left + s.px(6) + panel::width(&shown, false, TEXT, s) + 1;
                    p.vline(x, r.top + s.px(5), r.bottom - s.px(5), theme::text());
                }
            }
            Part::More(_) => {
                panel::face(p, r, false, hot, s);
                let dot = s.px(2).max(2);
                let cy = r.top + r.height() / 2 - dot / 2;
                for n in -1..=1 {
                    let cx = r.left + r.width() / 2 + n * s.px(5) - dot / 2;
                    p.fill(Rect::sized(cx, cy, dot, dot), theme::text());
                }
            }
            _ => {
                // A button: the main answer of the pairing box filled.
                let primary = matches!(part, Part::Pair | Part::TryAgain | Part::Done) && item.enabled;
                panel::face(p, r, primary, hot && item.enabled, s);
                let label = self.bt_label(part);
                let w = panel::width(&label, false, TEXT, s);
                let color = if primary { theme::on_accent() } else if item.enabled { theme::text() } else { theme::text_disabled() };
                panel::text_in(p, r, r.left + (r.width() - w) / 2, &label, color, false, s);
            }
        }
    }

    /// A device's icon, name and lines under it (each its colour) in its
    /// row, kept clear of the `buttons` pixels at its right.
    fn paint_bt_device(&self, p: &mut Painter<'_>, r: Rect, device: &DeviceStatus, name: &str, lines: &[(String, crate::win32::gfx::Rgb)], buttons: i32, enabled: bool) {
        let s = self.scale;
        let size = s.px(16);
        icons::draw(p, &icons::builtin(bt::kind_icon(device.kind)), r.left + s.px(10), r.top + (r.height() - size) / 2, size, false);
        let text_left = r.left + s.px(34);
        let room = r.width() - s.px(34) - buttons;
        let fg = if enabled { theme::text() } else { theme::text_disabled() };
        panel::text(p, text_left, r.top + s.px(6), &panel::fit(name, room, true, TEXT, s), fg, true, TEXT, s);
        for (n, (text, color)) in lines.iter().enumerate() {
            let color = if enabled { *color } else { theme::text_disabled() };
            panel::text(p, text_left, r.top + s.px(25 + 16 * n as i32), &panel::fit(text, room, false, TEXT, s), color, false, TEXT, s);
        }
    }
}

/// How a line of text on the page looks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Heading,
    Note,
    Error,
}

/// Numbers the page's lines of text (their ids).
#[derive(Default)]
struct Lines(u8);

impl Lines {
    fn next(&mut self) -> u8 {
        self.0 = self.0.wrapping_add(1) % u8::MAX;
        self.0
    }

    /// A line of text in `style`, wrapped to the width. Returns the bottom.
    fn wrapped(&mut self, quick: &Quick, items: &mut Vec<Item<Id>>, style: Style, text: &str, left: i32, right: i32, y: i32) -> i32 {
        let s = quick.scale;
        let count = panel::wrap(text, right - left, TEXT, s).len().max(1) as i32;
        let height = count * s.px(LINE_H);
        let n = self.next();
        let part = match style {
            Style::Heading => Part::Heading(n),
            Style::Note => Part::Note(n),
            Style::Error => Part::Error(n),
        };
        items.push(Item::new(Id::Bt(part), Rect::sized(left, y, right - left, height), Role::Text, text, ""));
        y + height
    }

    /// One line (a heading, with room under it).
    fn one(&mut self, quick: &Quick, items: &mut Vec<Item<Id>>, style: Style, text: &str, left: i32, right: i32, y: i32) -> i32 {
        self.wrapped(quick, items, style, text, left, right, y) + quick.scale.px(6)
    }
}

/// A device's title when it has no name: its kind and address.
fn kind_name(kind: DeviceKind, address: Address) -> String {
    match kind {
        DeviceKind::Other => format!("Unknown device ({})", address.text()),
        kind => format!("{} ({})", kind.label(), address.text()),
    }
}

// ── Notices ──────────────────────────────────────────────────────────────

/// A notice about devices that connected or disconnected by themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub text: String,
    pub icon: Builtin,
}

/// Watches the connected devices, to tell the user about those that come
/// and go by themselves (headphones switched on, a mouse that slept), and
/// not about what they asked for themselves.
#[derive(Clone, Debug, Default)]
pub struct Watcher {
    /// The devices connected when last seen (None: not looked yet, or no
    /// adapter): their address, name and kind.
    seen: Option<Vec<(Address, String, DeviceKind, Option<String>)>>,
    /// What the user asked of a device (or of the radio, None), and when.
    asked: Vec<(Option<Address>, Instant)>,
}

impl Watcher {
    /// The user asked something: what it changes is their doing.
    pub fn asked(&mut self, request: &Request, now: Instant) {
        let about = match request {
            Request::Connect(a) | Request::Disconnect(a) | Request::Remove(a) | Request::Pair { address: a, .. } => Some(*a),
            Request::Power(_) => None,
            Request::Answer(_) => self.asked.iter().rev().find_map(|(a, _)| *a),
            Request::Scan(_) | Request::Rename { .. } => return,
        };
        self.asked.push((about, now));
    }

    /// The adapter now: the notice to show, if a device came or went by
    /// itself.
    pub fn see(&mut self, status: &Status, now: Instant) -> Option<Notice> {
        self.asked.retain(|(_, at)| now.duration_since(*at) < ASKED_FOR);
        if !status.present {
            self.seen = None;
            return None;
        }
        let connected: Vec<_> = status.devices.iter().filter(|d| d.connected).map(|d| (d.address, bt::device_name(d), d.kind, bt::battery_text(d))).collect();
        let before = self.seen.replace(connected.clone())?;
        let theirs = |address: Address| self.asked.iter().any(|(a, _)| a.is_none() || *a == Some(address));
        let came: Vec<_> = connected.iter().filter(|(a, ..)| !before.iter().any(|(b, ..)| b == a) && !theirs(*a)).collect();
        let went: Vec<_> = before.iter().filter(|(a, ..)| !connected.iter().any(|(b, ..)| b == a) && !theirs(*a)).collect();
        let (list, what) = if !came.is_empty() { (came, "connected") } else if !went.is_empty() { (went, "disconnected") } else { return None };
        let names: Vec<String> = list.iter().map(|(_, name, ..)| name.clone()).collect();
        let (icon, text) = match list.as_slice() {
            [(_, _, kind, battery)] => (bt::kind_icon(*kind), if what == "connected" { battery.clone().unwrap_or_default() } else { String::new() }),
            _ => (Builtin::BluetoothConnected, String::new()),
        };
        Some(Notice { title: format!("{} {what}", bt::joined(&names)), text, icon })
    }
}

// ── The shell's side ─────────────────────────────────────────────────────


impl Shell {
    fn bt_saved_key(&self) -> String {
        format!("{}\\{}", self.user.clone().unwrap_or_else(Token::legacy).hkcu().join("\\"), SAVED)
    }

    /// Whether notices show when a device connects or disconnects by
    /// itself: Bluetooth's switch among the senders of notices (#499; on
    /// its own page too), on unless the user turned it off.
    pub(super) fn bt_notices_on(&self) -> bool {
        self.app_prefs(notice::BLUETOOTH).enabled
    }

    pub(super) fn set_bt_notices(&mut self, on: bool) {
        let prefs = AppPrefs { enabled: on, ..self.app_prefs(notice::BLUETOOTH) };
        self.set_app_prefs(&App::bluetooth(), &prefs);
        registry::delete_value(&self.bt_saved_key(), "Notices");
        registry::flush();
        if let Some(page) = self.settings.as_mut().and_then(|w| w.bluetooth.as_mut()) {
            page.notices = on;
        }
    }

    /// Time passed: a device that connected or disconnected by itself gets
    /// a short, quiet notice that opens its Settings page (if the user
    /// lets Bluetooth send notices). Returns whether the screen changed.
    pub(super) fn tick_bluetooth_notices(&mut self, now: Instant) -> bool {
        if self.login.is_some() {
            return false;
        }
        let status = bt::tray_status_now();
        let Some(found) = self.bt_watch.see(&status, now) else {
            return false;
        };
        let notice = notice::Notice::new(App::bluetooth(), &found.title, &found.text)
            .glyph(found.icon)
            .action(notice::Action::Settings(Section::Bluetooth))
            .seconds(updates::NOTICE_SECONDS)
            .silent();
        self.post_notice(notice) != 0
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::shell::panel::Scale;
    use crate::shell::quick::{Snapshot, Tile, DEFAULT_TILES};

    const SCREEN: (i32, i32) = (1024, 768);

    fn device(n: u8, name: &str, kind: DeviceKind, paired: bool, connected: bool) -> DeviceStatus {
        DeviceStatus { address: Address([n, 0, 0, 0, 0, 0xAA]), le: n % 2 == 0, name: name.into(), kind, paired, connected, rssi: (!paired).then(|| -50 - 3 * n as i8), ..DeviceStatus::default() }
    }

    /// A fake host: the adapter, its devices, what it reports.
    fn adapter() -> Status {
        Status {
            present: true,
            adapter: "Intel 8087:0026".into(),
            powered: true,
            devices: vec![device(1, "Headphones", DeviceKind::Audio, true, true), device(2, "Keyboard", DeviceKind::Keyboard, true, false)],
            ..Status::default()
        }
    }

    fn open_with(status: Status, scale: Scale) -> Quick {
        let snap = Snapshot { bluetooth: status, ..Snapshot::default() };
        Quick::open(View::Bluetooth, Rect::sized(SCREEN.0 - 120, SCREEN.1 - 25, 16, 16), SCREEN, 34, scale, snap, DEFAULT_TILES.to_vec(), false)
    }

    fn open(status: Status) -> Quick {
        open_with(status, Scale::NORMAL)
    }

    /// The adapter reports `status` now.
    fn report(quick: &mut Quick, status: Status, now: Instant) -> bool {
        let snap = Snapshot { bluetooth: status, ..quick.snap.clone() };
        quick.show(snap, now)
    }

    fn item(quick: &Quick, part: Part) -> Item<Id> {
        quick.items().into_iter().find(|i| i.id == Id::Bt(part)).unwrap_or_else(|| panic!("{part:?} shown: {:?}", quick.items().iter().map(|i| i.id).collect::<Vec<_>>()))
    }

    fn has(quick: &Quick, part: Part) -> bool {
        quick.items().iter().any(|i| i.id == Id::Bt(part))
    }

    fn click(quick: &mut Quick, part: Part, now: Instant) -> Outcome {
        let r = item(quick, part).rect;
        quick.press(r.left + r.width() / 2, r.top + r.height() / 2, now)
    }

    fn texts(quick: &Quick) -> Vec<String> {
        quick.items().iter().filter(|i| matches!(i.id, Id::Bt(Part::Heading(_) | Part::Note(_) | Part::Error(_))) && !i.name.is_empty()).map(|i| i.name.clone()).collect()
    }

    fn paints(quick: &Quick) {
        let mut surface = crate::win32::gfx::Surface::new(SCREEN.0, SCREEN.1, 24);
        let clip = crate::win32::gfx::Region::from_rect(Rect::sized(0, 0, SCREEN.0, SCREEN.1));
        let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        quick.paint(&mut p);
    }

    #[test]
    fn off_the_page_has_the_switch_and_says_what_to_do() {
        let quick = open(Status { powered: false, devices: Vec::new(), ..adapter() });
        assert!(texts(&quick).contains(&"Turn Bluetooth on to use your devices.".to_string()));
        assert!(!has(&quick, Part::Search), "nothing to search with the radio off");
        assert_eq!(quick.items().iter().find(|i| i.id == Id::BluetoothSwitch).map(panel::describe).as_deref(), Some("Bluetooth, switch, Off"));
        paints(&quick);
    }

    #[test]
    fn my_devices_have_their_icon_name_state_battery_and_one_action() {
        let mut status = adapter();
        status.devices[0].battery = Some(80);
        status.devices[1].battery = Some(9);
        let quick = open(status);
        let row = |n| panel::describe(&item(&quick, Part::Device(n)));
        assert_eq!(row(0), "Headphones, text, Audio, Connected, Battery 80 %");
        assert_eq!(row(1), "Keyboard, text, Keyboard, Not connected, Battery low: 9 %");
        assert_eq!(panel::describe(&item(&quick, Part::Toggle(0))), "Disconnect Headphones, button");
        assert_eq!(panel::describe(&item(&quick, Part::Toggle(1))), "Connect Keyboard, button");
        assert_eq!(quick.bt_label(Part::Toggle(0)), "Disconnect");
        assert_eq!(bt::kind_icon(DeviceKind::Audio), Builtin::Headphones);
        assert_eq!(bt::kind_icon(DeviceKind::Keyboard), Builtin::Keyboard);
        paints(&quick);
    }

    #[test]
    fn connect_and_disconnect_ask_the_adapter_and_connecting_shows() {
        let now = crate::shell::now();
        let mut quick = open(adapter());
        assert_eq!(click(&mut quick, Part::Toggle(0), now), Outcome::Bluetooth(Request::Disconnect(Address([1, 0, 0, 0, 0, 0xAA]))));
        assert_eq!(click(&mut quick, Part::Toggle(1), now), Outcome::Bluetooth(Request::Connect(Address([2, 0, 0, 0, 0, 0xAA]))));
        // The adapter connects it: "Connecting…", and the button waits.
        let mut status = adapter();
        status.devices[1].connecting = true;
        report(&mut quick, status, now);
        assert_eq!(item(&quick, Part::Device(1)).state, "Keyboard, Connecting…");
        assert_eq!(quick.bt_label(Part::Toggle(1)), "Connecting…");
        assert!(!item(&quick, Part::Toggle(1)).enabled);
        assert_eq!(click(&mut quick, Part::Toggle(1), now), Outcome::Nothing);
        // It did not answer: the adapter says why, in words, as an error.
        let mut status = adapter();
        status.message = Some("Keyboard couldn't be connected: it didn't answer. Make sure it is turned on and nearby.".into());
        status.failed = Some(Address([2, 0, 0, 0, 0, 0xAA]));
        report(&mut quick, status, now);
        assert!(quick.items().iter().any(|i| matches!(i.id, Id::Bt(Part::Error(_))) && i.name.starts_with("Keyboard couldn't be connected")));
        // The radio off: neither can be used.
        let mut quick = open(Status { powered: false, ..adapter() });
        assert!(!item(&quick, Part::Toggle(1)).enabled);
        assert_eq!(quick.bt_activate(Part::Toggle(1), now), Outcome::Nothing);
        paints(&quick);
    }

    #[test]
    fn the_more_menu_renames_removes_and_leads_to_settings() {
        let now = crate::shell::now();
        let mut quick = open(adapter());
        assert!(!has(&quick, Part::Rename));
        assert_eq!(click(&mut quick, Part::More(1), now), Outcome::Redraw);
        assert_eq!(item(&quick, Part::More(1)).state, "open");
        for part in [Part::Rename, Part::Remove, Part::Properties] {
            assert!(has(&quick, part), "{part:?}");
        }
        // Rename: the name to type, the focus in it.
        assert_eq!(click(&mut quick, Part::Rename, now), Outcome::Redraw);
        assert_eq!(quick.focus.id, Some(Id::Bt(Part::Name)));
        assert_eq!(panel::describe(&item(&quick, Part::Name)), "New name for Keyboard, edit, Keyboard");
        for _ in 0.."Keyboard".len() {
            quick.key(Key::Backspace, Mods::default(), now);
        }
        assert!(!item(&quick, Part::SaveName).enabled, "no empty name");
        for c in "Desk keys".chars() {
            assert_eq!(quick.key(Key::Char(c), Mods::default(), now), Outcome::Redraw);
        }
        assert_eq!(quick.view, View::Bluetooth, "Backspace in the name did not go back");
        assert_eq!(quick.key(Key::Enter, Mods::default(), now), Outcome::Bluetooth(Request::Rename { address: Address([2, 0, 0, 0, 0, 0xAA]), name: "Desk keys".into() }));
        assert!(quick.bt.renaming.is_none());
        assert_eq!(quick.focus.id, Some(Id::Bt(Part::More(1))), "back on its menu");
        // Escape cancels a rename without closing the panel.
        click(&mut quick, Part::More(1), now);
        click(&mut quick, Part::Rename, now);
        assert_eq!(quick.key(Key::Escape, Mods::default(), now), Outcome::Redraw);
        assert!(quick.bt.renaming.is_none());
        // Remove asks first; Keep it keeps it.
        click(&mut quick, Part::More(1), now);
        assert_eq!(click(&mut quick, Part::Remove, now), Outcome::Redraw);
        assert!(texts(&quick).iter().any(|t| t.starts_with("Remove Keyboard? To use it again")));
        assert_eq!(click(&mut quick, Part::CancelRemove, now), Outcome::Redraw);
        assert!(!has(&quick, Part::ConfirmRemove));
        click(&mut quick, Part::More(1), now);
        click(&mut quick, Part::Remove, now);
        assert_eq!(click(&mut quick, Part::ConfirmRemove, now), Outcome::Bluetooth(Request::Remove(Address([2, 0, 0, 0, 0, 0xAA]))));
        // Properties: Settings' page.
        click(&mut quick, Part::More(0), now);
        assert_eq!(click(&mut quick, Part::Properties, now), Outcome::Settings(Section::Bluetooth));
        // Esc closes an open menu before the panel.
        click(&mut quick, Part::More(0), now);
        assert_eq!(quick.key(Key::Escape, Mods::default(), now), Outcome::Redraw);
        assert_eq!(quick.bt.menu, None);
        assert_eq!(quick.key(Key::Escape, Mods::default(), now), Outcome::Close);
    }

    #[test]
    fn a_device_removed_closes_what_was_open_for_it() {
        let now = crate::shell::now();
        let mut quick = open(adapter());
        click(&mut quick, Part::More(1), now);
        let mut status = adapter();
        status.devices.pop();
        assert!(report(&mut quick, status, now));
        assert_eq!(quick.bt, State::default());
        assert!(!has(&quick, Part::Device(1)));
    }

    #[test]
    fn searching_starts_at_once_and_lists_devices_strongest_first_without_the_paired() {
        let now = crate::shell::now();
        let mut quick = open(adapter());
        assert_eq!(quick.bt_label(Part::Search), "Add a device");
        assert_eq!(click(&mut quick, Part::Search, now), Outcome::Bluetooth(Request::Scan(true)));
        let mut status = Status { scanning: true, ..adapter() };
        report(&mut quick, status.clone(), now);
        assert_eq!(quick.bt_label(Part::Search), "Stop");
        assert!(texts(&quick).contains(&"Searching… Put the device in pairing mode.".to_string()));
        // Found as they come: the strongest first; no name: "Unknown device".
        status.devices.push(device(7, "", DeviceKind::Mouse, false, false));
        status.devices.push(device(3, "MX Keys", DeviceKind::Keyboard, false, false));
        status.devices.push(device(5, "Speaker", DeviceKind::Audio, false, false));
        report(&mut quick, status.clone(), now);
        let found: Vec<String> = (0..3).map(|n| panel::describe(&item(&quick, Part::Found(n)))).collect();
        assert_eq!(found, ["MX Keys, button, Keyboard, strong signal", "Speaker, button, Audio, OTW can't use these yet, unavailable", "Unknown device (AA:00:00:00:00:07), button, Mouse, good signal"]);
        assert!(!has(&quick, Part::Found(3)), "the paired are not repeated");
        // About half a minute on, the adapter stops: Search again.
        status.scanning = false;
        report(&mut quick, status.clone(), now);
        assert_eq!(quick.bt_label(Part::Search), "Search again");
        assert_eq!(item(&quick, Part::Search).name, "Search again");
        assert_eq!(click(&mut quick, Part::Search, now), Outcome::Bluetooth(Request::Scan(true)));
        // Stop while searching.
        report(&mut quick, Status { scanning: true, ..status.clone() }, now);
        assert_eq!(click(&mut quick, Part::Search, now), Outcome::Bluetooth(Request::Scan(false)));
        // Nothing found: what to do.
        report(&mut quick, adapter(), now);
        assert!(texts(&quick).iter().any(|t| t.starts_with("Nothing found.")));
        paints(&quick);
    }

    fn searching_with_mouse() -> (Quick, Status, Address) {
        let mut quick = open(adapter());
        quick.bt.searched = true;
        let mut status = Status { scanning: true, ..adapter() };
        status.devices.push(device(4, "MX Master", DeviceKind::Mouse, false, false));
        report(&mut quick, status.clone(), crate::shell::now());
        (quick, status, Address([4, 0, 0, 0, 0, 0xAA]))
    }

    #[test]
    fn pairing_with_a_number_to_compare_shows_it_large_and_connects() {
        let now = crate::shell::now();
        let (mut quick, mut status, mouse) = searching_with_mouse();
        assert_eq!(click(&mut quick, Part::Found(0), now), Outcome::Bluetooth(Request::Pair { address: mouse, le: true }));
        assert_eq!(quick.bt_card().unwrap().line, "Connecting… Make sure MX Master is in pairing mode.");
        assert!(!quick.focus.ring, "a click shows no ring");
        // Another device cannot be paired meanwhile: the box is the list's
        // place until it is done.
        status.devices[2].connecting = true;
        status.devices.push(device(6, "Pad", DeviceKind::Gamepad, false, false));
        report(&mut quick, status.clone(), now);
        assert!(!has(&quick, Part::Found(0)) && !has(&quick, Part::Search));
        assert_eq!(quick.bt_activate(Part::Found(0), now), Outcome::Nothing);
        // The number.
        status.prompt = Some(Prompt::Confirm { address: mouse, name: "MX Master".into(), passkey: 482913 });
        report(&mut quick, status.clone(), now);
        let card = quick.bt_card().unwrap();
        assert_eq!(card.title, "Pairing with MX Master");
        assert_eq!(card.digits.as_deref(), Some("482 913"));
        assert_eq!(card.line, "Check that MX Master shows 482 913, then press Pair.");
        assert_eq!(item(&quick, Part::Digits).name, "482 913");
        assert!(item(&quick, Part::Digits).rect.height() >= 38);
        paints(&quick);
        assert_eq!(click(&mut quick, Part::Pair, now), Outcome::Bluetooth(Request::Answer(true)));
        // Paired, then connected: "Connected", and in My devices.
        status.prompt = None;
        status.devices[2].paired = true;
        report(&mut quick, status.clone(), now);
        assert_eq!(quick.bt.pairing.as_ref().unwrap().step, Step::Connecting, "paired, its channels not up yet");
        status.devices[2].connecting = false;
        status.devices[2].connected = true;
        report(&mut quick, status.clone(), now);
        let card = quick.bt_card().unwrap();
        assert_eq!((card.title.as_str(), card.line.as_str()), ("Connected", "MX Master is paired and ready to use."));
        assert!(quick.items().iter().any(|i| matches!(i.id, Id::Bt(Part::Device(_))) && i.name == "MX Master"));
        assert_eq!(click(&mut quick, Part::Done, now), Outcome::Redraw);
        assert!(quick.bt_card().is_none());
    }

    #[test]
    fn a_keyboard_types_its_pin_and_the_panel_waits() {
        let now = crate::shell::now();
        let mut quick = open(adapter());
        let keys = Address([2, 0, 0, 0, 0, 0xBB]);
        let mut status = adapter();
        status.devices.push(DeviceStatus { address: keys, kind: DeviceKind::Keyboard, ..DeviceStatus::default() });
        status.prompt = Some(Prompt::Type { address: keys, name: String::new(), passkey: 7046 });
        report(&mut quick, status, now);
        let card = quick.bt_card().unwrap();
        assert_eq!(card.title, "Pairing with Keyboard (BB:00:00:00:00:02)");
        assert_eq!(card.digits.as_deref(), Some("007 046"));
        assert_eq!(card.line, "Type 007046 on the keyboard, then press Enter on it.");
        assert_eq!(card.buttons, [Part::Cancel], "nothing to agree to: it is typed on the device");
        // Waiting on the keyboard does not time out.
        assert!(!quick.bt_tick(now + PAIR_TIMEOUT * 2));
        assert_eq!(click(&mut quick, Part::Cancel, now), Outcome::Bluetooth(Request::Answer(false)));
        // A device with no screen: asked, not compared.
        let mut quick = open(adapter());
        let mut status = adapter();
        status.prompt = Some(Prompt::Accept { address: keys, name: String::new() });
        report(&mut quick, status, now);
        assert_eq!(quick.bt_card().unwrap().line, "The device has no screen to show a number. Pair with it?");
        paints(&quick);
    }

    #[test]
    fn a_failed_pairing_says_why_and_offers_to_try_again() {
        let now = crate::shell::now();
        let (mut quick, mut status, mouse) = searching_with_mouse();
        click(&mut quick, Part::Found(0), now);
        status.message = Some("Pairing with MX Master failed: the numbers didn't match.".into());
        status.failed = Some(mouse);
        report(&mut quick, status.clone(), now);
        let card = quick.bt_card().unwrap();
        assert_eq!(card.title, "Couldn't pair with MX Master");
        assert_eq!(card.line, "Pairing with MX Master failed: the numbers didn't match.");
        assert!(card.failed);
        assert_eq!(quick.focus.id, Some(Id::Bt(Part::TryAgain)));
        paints(&quick);
        assert_eq!(click(&mut quick, Part::TryAgain, now), Outcome::Bluetooth(Request::Pair { address: mouse, le: true }));
        // The device never answers: after a while, said so.
        status.message = None;
        status.failed = None;
        report(&mut quick, status.clone(), now);
        assert!(!quick.bt_tick(now + PAIR_TIMEOUT / 2));
        assert!(quick.tick(now + PAIR_TIMEOUT));
        assert_eq!(quick.bt_card().unwrap().line, "MX Master didn't answer. Make sure it is turned on, nearby and in pairing mode.");
        // Cancel: back to the list.
        assert_eq!(click(&mut quick, Part::Cancel, now), Outcome::Redraw);
        assert!(quick.bt_card().is_none());
        assert!(has(&quick, Part::Found(0)));
        // Cancelled while connecting: the connection goes.
        click(&mut quick, Part::Found(0), now);
        assert_eq!(click(&mut quick, Part::Cancel, now), Outcome::Bluetooth(Request::Disconnect(mouse)));
    }

    #[test]
    fn the_page_reaches_everything_from_the_keyboard() {
        let now = crate::shell::now();
        let snap = Snapshot { bluetooth: adapter(), ..Snapshot::default() };
        let mut quick = Quick::open(View::Bluetooth, Rect::sized(SCREEN.0 - 120, SCREEN.1 - 25, 16, 16), SCREEN, 34, Scale::NORMAL, snap, vec![Tile::Bluetooth], true);
        let mut order = Vec::new();
        for _ in 0..8 {
            order.push(quick.focus.id.unwrap());
            quick.key(Key::Tab, Mods::default(), now);
        }
        assert_eq!(
            order,
            [Id::Back, Id::BluetoothSwitch, Id::Bt(Part::Toggle(0)), Id::Bt(Part::More(0)), Id::Bt(Part::Toggle(1)), Id::Bt(Part::More(1)), Id::Bt(Part::Search), Id::Link(Section::Bluetooth)]
        );
        // Enter on "…", then Enter on Rename: typing.
        quick.focus.id = Some(Id::Bt(Part::More(1)));
        quick.key(Key::Enter, Mods::default(), now);
        assert_eq!(quick.focus.id, Some(Id::Bt(Part::Rename)));
        quick.key(Key::Enter, Mods::default(), now);
        assert_eq!(quick.focus.id, Some(Id::Bt(Part::Name)));
        assert_eq!(quick.spoken().as_deref(), Some("New name for Keyboard, edit, Keyboard"));
    }

    #[test]
    fn the_page_fits_at_every_scale_with_a_pairing_and_many_devices() {
        let mut status = adapter();
        status.scanning = true;
        for n in 10..20 {
            status.devices.push(device(n, &format!("Mouse {n}"), DeviceKind::Mouse, false, false));
            status.devices.push(device(n + 20, &format!("Pad {n}"), DeviceKind::Gamepad, true, false));
        }
        status.prompt = Some(Prompt::Confirm { address: Address([10, 0, 0, 0, 0, 0xAA]), name: "Mouse 10".into(), passkey: 1 });
        for scale in [Scale(100), Scale(125), Scale(150), Scale(200)] {
            let mut quick = open_with(status.clone(), scale);
            quick.bt.searched = true;
            quick.bt.menu = Some(Address([1, 0, 0, 0, 0, 0xAA]));
            quick.place();
            let r = quick.rect;
            assert!(r.top >= 0 && r.bottom <= SCREEN.1 - 34);
            let items = quick.items();
            for (i, a) in items.iter().enumerate().filter(|(_, a)| a.role.focusable()) {
                assert!(a.rect.left >= r.left && a.rect.right <= r.right, "{scale:?}: {:?} outside", a.id);
                for b in items[i + 1..].iter().filter(|b| b.role.focusable()) {
                    let overlap = a.rect.left < b.rect.right && b.rect.left < a.rect.right && a.rect.top < b.rect.bottom && b.rect.top < a.rect.bottom;
                    assert!(!overlap, "{scale:?}: {:?} and {:?}", a.id, b.id);
                }
            }
            paints(&quick);
        }
        let quick = open(status.clone());
        assert!(quick.items().iter().any(|i| i.name.starts_with("and ") && i.name.ends_with(" more in Bluetooth settings")));
        assert!(quick.items().iter().any(|i| i.id == Id::Link(Section::Bluetooth)));
        // Large scales on small screens: what is found is cut short, then
        // the paired, and the way to Settings stays on the panel.
        for (screen, scale) in [((1024, 768), Scale(200)), ((800, 600), Scale(150)), ((1920, 1080), Scale(200))] {
            let snap = Snapshot { bluetooth: Status { prompt: None, ..status.clone() }, ..Snapshot::default() };
            let mut quick = Quick::open(View::Bluetooth, Rect::sized(screen.0 - 100, screen.1 - 25, 16, 16), screen, 34, scale, snap, DEFAULT_TILES.to_vec(), false);
            quick.bt.searched = true;
            quick.place();
            let ids: Vec<Id> = quick.items().iter().map(|i| i.id).collect();
            assert!(ids.contains(&Id::Link(Section::Bluetooth)), "{screen:?} {scale:?}: {ids:?}");
            assert!(ids.contains(&Id::Bt(Part::Toggle(0))), "{screen:?} {scale:?}: a paired device at least: {ids:?}");
        }
    }

    /// Every state of the page painted at 100 % and 150 %; with
    /// `OTW_SHOTS` set to a folder, each is kept there as a PPM picture
    /// of the panel (to look at: the issue asks for them checked).
    #[test]
    fn every_state_paints_at_100_and_150_percent() {
        let mouse = Address([4, 0, 0, 0, 0, 0xAA]);
        let mut found = Status { scanning: true, ..adapter() };
        found.devices[0].battery = Some(80);
        found.devices[1].battery = Some(9);
        found.devices.push(device(4, "MX Master", DeviceKind::Mouse, false, false));
        found.devices.push(device(9, "", DeviceKind::Keyboard, false, false));
        found.devices.push(device(6, "Speaker", DeviceKind::Audio, false, false));
        let confirm = Status { prompt: Some(Prompt::Confirm { address: mouse, name: "MX Master".into(), passkey: 482913 }), ..found.clone() };
        let pin = Status { prompt: Some(Prompt::Type { address: Address([9, 0, 0, 0, 0, 0xAA]), name: String::new(), passkey: 70461 }), ..found.clone() };
        let mut connected = found.clone();
        connected.scanning = false;
        connected.devices[2].paired = true;
        connected.devices[2].connected = true;
        let failed = Status { message: Some("Pairing with MX Master failed: the numbers didn't match.".into()), failed: Some(mouse), scanning: false, ..found.clone() };
        let mut connecting = adapter();
        connecting.devices[1].connecting = true;
        let states: Vec<(&str, Status, Option<Step>, bool)> = vec![
            ("off", Status { powered: false, ..adapter() }, None, false),
            ("on", connecting, None, false),
            ("searching", found.clone(), None, true),
            ("compare", confirm, Some(Step::Connecting), true),
            ("pin", pin, None, true),
            ("connected", connected, Some(Step::Done { connected: true }), true),
            ("failed", failed, Some(Step::Failed("Pairing with MX Master failed: the numbers didn't match.".into())), true),
        ];
        let folder = ::std::env::var("OTW_SHOTS").ok();
        for scale in [Scale(100), Scale(150)] {
            for (name, status, step, searched) in &states {
                let mut quick = open_with(status.clone(), scale);
                quick.bt.searched = *searched;
                if let Some(step) = step {
                    let device = status.devices.iter().find(|d| d.address == mouse).cloned().unwrap_or_default();
                    quick.bt.pairing = Some(Pairing { device, since: crate::shell::now(), step: step.clone() });
                }
                if *name == "on" {
                    quick.bt.menu = Some(Address([2, 0, 0, 0, 0, 0xAA]));
                }
                quick.place();
                let mut surface = crate::win32::gfx::Surface::new(SCREEN.0, SCREEN.1, 24);
                let clip = crate::win32::gfx::Region::from_rect(Rect::sized(0, 0, SCREEN.0, SCREEN.1));
                let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
                quick.paint(&mut p);
                let r = quick.rect;
                // Something was drawn inside the panel, nothing outside.
                assert!(surface.get(r.left + r.width() / 2, r.top + 2).is_some_and(|c| c != 0));
                assert_eq!(surface.get(r.left - 2, r.top + 2), Some(0));
                if let Some(folder) = &folder {
                    let mut ppm = format!("P6\n{} {}\n255\n", r.width(), r.height()).into_bytes();
                    for y in r.top..r.bottom {
                        for x in r.left..r.right {
                            let c = surface.get(x, y).unwrap_or(0);
                            ppm.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]);
                        }
                    }
                    ::std::fs::write(format!("{folder}/bt-{name}-{}.ppm", scale.0), ppm).unwrap();
                }
            }
        }
    }

    #[test]
    fn notices_name_devices_that_come_and_go_by_themselves() {
        let start = crate::shell::now();
        let mut watcher = Watcher::default();
        let mut status = adapter();
        assert_eq!(watcher.see(&status, start), None, "the first look is only a look");
        // The keyboard wakes up.
        status.devices[1].connected = true;
        status.devices[1].battery = Some(60);
        let notice = watcher.see(&status, start).unwrap();
        assert_eq!(notice, Notice { title: "Keyboard connected".into(), text: "Battery 60 %".into(), icon: Builtin::Keyboard });
        // Both go (the adapter's radio stopped by itself): one notice.
        let mut gone = status.clone();
        gone.devices.iter_mut().for_each(|d| d.connected = false);
        assert_eq!(watcher.see(&gone, start).unwrap().title, "Headphones and Keyboard disconnected");
        // What the user asked is not news.
        watcher.asked(&Request::Connect(Address([2, 0, 0, 0, 0, 0xAA])), start);
        let mut back = gone.clone();
        back.devices[1].connected = true;
        assert_eq!(watcher.see(&back, start), None);
        // ... for a while.
        let later = start + ASKED_FOR;
        assert_eq!(watcher.see(&gone, later).unwrap().title, "Keyboard disconnected");
        watcher.asked(&Request::Power(true), later);
        assert_eq!(watcher.see(&status, later), None, "the radio: everything");
        assert_eq!(watcher.see(&Status::default(), later), None);
    }
}
