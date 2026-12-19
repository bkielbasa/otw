//! The Bluetooth & devices page of the Settings window, and the taskbar's
//! Bluetooth icon. The page shows the adapter (or that there is none), its
//! radio, a scan, the devices it knows, and a pairing that waits for the
//! user (a number to compare or to type, or just "pair?"). It changes
//! nothing itself: what the user asks becomes a [`Request`] the shell
//! sends to the kernel's Bluetooth host, and the page shows the
//! [`Status`] the host reports, read again while the page is open.
//!
//! What a device is called, how it is listed and its state in words are
//! here, for this page, the taskbar's icon and its panel (`bt_panel`)
//! alike.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::form::{self, BUTTON_H, SWITCH_H};
use super::icons::{self, Builtin};
use super::{fit, settings::Section, Key, Mods, Shell, TRAY_SLOT};
use crate::platform::bluetooth::{self, Address, DeviceKind, DeviceStatus, Prompt, Request, Status};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// A device's row in the list.
const ROW: i32 = 40;
/// The pairing panel's height.
const PROMPT_H: i32 = 66;
const ACTION_W: i32 = 84;
/// The switch for notices.
const NOTICES: &str = "Show a notice when a device connects or disconnects by itself";
/// How often the open page asks the adapter again.
const REFRESH: std::time::Duration = std::time::Duration::from_millis(250);

/// What a click or key asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Request(Request),
    /// Show notices when devices connect or disconnect by themselves.
    Notices(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Power,
    Scan,
    /// The pairing panel's first button (Yes, Pair) or second (No, Cancel).
    Answer(bool),
    /// Device `index` (in the order shown)'s button: Pair or Remove.
    Device(usize),
    /// The switch for notices.
    Notices,
}

/// A passkey as both sides show it: six digits.
pub fn passkey_text(passkey: u32) -> String {
    format!("{:06}", passkey % 1_000_000)
}

/// What the pairing panel says.
pub fn prompt_text(prompt: &Prompt) -> String {
    let name = |name: &str, address: &Address| if name.is_empty() { address.text() } else { name.to_string() };
    match prompt {
        Prompt::Confirm { address, name: n, passkey } => format!("Does {} show {}?", name(n, address), passkey_text(*passkey)),
        Prompt::Type { address, name: n, passkey } => format!("Type {} on {}, then press Enter.", passkey_text(*passkey), name(n, address)),
        Prompt::Accept { address, name: n } => format!("Pair with {}?", name(n, address)),
    }
}

/// The pairing panel's buttons: (label, the answer it gives).
pub fn prompt_buttons(prompt: &Prompt) -> &'static [(&'static str, bool)] {
    match prompt {
        Prompt::Confirm { .. } => &[("Yes", true), ("No", false)],
        Prompt::Type { .. } => &[("Cancel", false)],
        Prompt::Accept { .. } => &[("Pair", true), ("Cancel", false)],
    }
}

/// A device's state in words.
pub fn device_state(device: &DeviceStatus) -> &'static str {
    match (device.connected, device.connecting, device.paired) {
        (true, _, _) => "Connected",
        (false, true, _) => "Connecting…",
        (false, false, true) => "Paired",
        (false, false, false) => "Not paired",
    }
}

/// What to call a device: its name, or, while it has given none,
/// "Unknown device" and its address (never an empty row).
pub fn device_name(device: &DeviceStatus) -> String {
    if device.name.trim().is_empty() {
        format!("Unknown device ({})", device.address.text())
    } else {
        device.name.clone()
    }
}

/// Below this many percent a battery is low, and the lists warn.
pub const LOW_BATTERY: u8 = 15;

/// Whether the device says its battery is low.
pub fn battery_low(device: &DeviceStatus) -> bool {
    device.battery.is_some_and(|b| b < LOW_BATTERY)
}

/// Its battery in words, where the device reports it ("Battery 80 %",
/// "Battery low: 9 %": said, not only coloured).
pub fn battery_text(device: &DeviceStatus) -> Option<String> {
    let level = device.battery?.min(100);
    Some(if battery_low(device) { format!("Battery low: {level} %") } else { format!("Battery {level} %") })
}

/// The paired devices, in the adapter's order: the one used most
/// recently first.
pub fn paired(status: &Status) -> Vec<DeviceStatus> {
    status.devices.iter().filter(|d| d.paired).cloned().collect()
}

/// The devices a search found that are not paired: the strongest signal
/// first (the nearest, most likely the one being paired), those that gave
/// none last.
pub fn found(status: &Status) -> Vec<DeviceStatus> {
    let mut found: Vec<DeviceStatus> = status.devices.iter().filter(|d| !d.paired).cloned().collect();
    found.sort_by_key(|d| core::cmp::Reverse(d.rssi.map_or(i32::MIN, i32::from)));
    found
}

/// The devices in the order the page lists them: paired first (the most
/// recently used first), then those found that OTW can use, then the
/// rest, each the strongest first.
pub fn ordered(status: &Status) -> Vec<DeviceStatus> {
    let mut found = found(status);
    found.sort_by_key(|d| !d.kind.supported());
    let mut devices = paired(status);
    devices.extend(found);
    devices
}

/// A device's icon, by its kind.
pub fn kind_icon(kind: DeviceKind) -> Builtin {
    match kind {
        DeviceKind::Keyboard | DeviceKind::Combo => Builtin::Keyboard,
        DeviceKind::Mouse => Builtin::Mouse,
        DeviceKind::Gamepad => Builtin::Gamepad,
        DeviceKind::Audio => Builtin::Headphones,
        DeviceKind::Phone => Builtin::Phone,
        DeviceKind::Computer => Builtin::Computer,
        DeviceKind::Other => Builtin::Bluetooth,
    }
}

/// A passkey as one reads it aloud: two groups of three ("482 913").
pub fn passkey_grouped(passkey: u32) -> String {
    let text = passkey_text(passkey);
    format!("{} {}", &text[..3], &text[3..])
}

/// Names in a sentence: "Mouse", "Keyboard and Mouse", "A, B and C".
pub fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What a device's button does, if it has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Pair,
    Remove,
}

pub fn action(device: &DeviceStatus) -> Option<Action> {
    if device.paired {
        Some(Action::Remove)
    } else if device.kind.supported() {
        Some(Action::Pair)
    } else {
        None
    }
}

pub struct Page {
    pub rect: Rect,
    pub status: Status,
    /// The devices as listed (`ordered`).
    pub devices: Vec<DeviceStatus>,
    /// When the adapter was last asked.
    pub read_at: Option<std::time::Instant>,
    /// Notices show when a device connects or disconnects by itself.
    pub notices: bool,
}

impl Page {
    pub fn new(rect: Rect) -> Self {
        Self { rect, status: Status::default(), devices: Vec::new(), read_at: None, notices: true }
    }

    /// What the adapter says now. Returns whether anything changed.
    pub fn show(&mut self, status: Status) -> bool {
        self.read_at = Some(crate::shell::now());
        if status == self.status {
            return false;
        }
        self.devices = ordered(&status);
        self.status = status;
        true
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn top(&self) -> i32 {
        self.rect.top + 14
    }

    fn width(&self) -> i32 {
        self.rect.right - 18 - self.left()
    }

    /// The radio's switch.
    pub fn power_rect(&self) -> Rect {
        form::switch_rect(self.left(), self.top() + 72, "Off")
    }

    pub fn scan_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - ACTION_W, self.top() + 72 + (SWITCH_H - BUTTON_H) / 2, ACTION_W, BUTTON_H)
    }

    /// Where the message is, under the switch.
    fn message_top(&self) -> i32 {
        self.top() + 72 + SWITCH_H + 12
    }

    /// The pairing panel (when a pairing waits).
    pub fn prompt_rect(&self) -> Option<Rect> {
        self.status.prompt.as_ref()?;
        let top = self.message_top() + if self.status.message.is_some() { 22 } else { 0 };
        Some(Rect::sized(self.left(), top, self.width(), PROMPT_H))
    }

    /// The pairing panel's button giving `answer`.
    pub fn answer_rect(&self, answer: bool) -> Option<Rect> {
        let panel = self.prompt_rect()?;
        let buttons = prompt_buttons(self.status.prompt.as_ref()?);
        let index = buttons.iter().position(|&(_, a)| a == answer)? as i32;
        let count = buttons.len() as i32;
        let left = panel.right - 12 - count * (ACTION_W + 6) + 6 + index * (ACTION_W + 6);
        Some(Rect::sized(left, panel.bottom - 10 - BUTTON_H, ACTION_W, BUTTON_H))
    }

    /// Where the list of devices starts (its heading).
    fn list_top(&self) -> i32 {
        match self.prompt_rect() {
            Some(panel) => panel.bottom + 14,
            None => self.message_top() + if self.status.message.is_some() { 22 } else { 0 } + 4,
        }
    }

    /// How many devices' rows fit (above the switch for notices).
    pub fn visible_rows(&self) -> usize {
        ((self.notices_rect().top - 30 - (self.list_top() + 24)) / ROW).max(0) as usize
    }

    /// The switch for notices, at the bottom.
    pub fn notices_rect(&self) -> Rect {
        form::switch_rect(self.left(), self.rect.bottom - 14 - SWITCH_H, NOTICES)
    }

    /// Device `index`'s row, when it is shown.
    pub fn row_rect(&self, index: usize) -> Option<Rect> {
        if index >= self.devices.len().min(self.visible_rows()) {
            return None;
        }
        Some(Rect::sized(self.left(), self.list_top() + 24 + index as i32 * ROW, self.width(), ROW - 4))
    }

    /// Device `index`'s button (Pair, Remove), when it has one.
    pub fn action_rect(&self, index: usize) -> Option<Rect> {
        let row = self.row_rect(index)?;
        action(&self.devices[index])?;
        Some(Rect::sized(row.right - 8 - ACTION_W, row.top + (row.height() - BUTTON_H) / 2, ACTION_W, BUTTON_H))
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if !self.status.present {
            return None;
        }
        if self.power_rect().contains(x, y) {
            return Some(Hit::Power);
        }
        if self.scan_rect().contains(x, y) {
            return Some(Hit::Scan);
        }
        if self.notices_rect().contains(x, y) {
            return Some(Hit::Notices);
        }
        for answer in [true, false] {
            if self.answer_rect(answer).is_some_and(|r| r.contains(x, y)) {
                return Some(Hit::Answer(answer));
            }
        }
        (0..self.devices.len()).find(|&i| self.action_rect(i).is_some_and(|r| r.contains(x, y))).map(Hit::Device)
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        let status = &self.status;
        let request = match self.hit(x, y) {
            None => return Outcome::Nothing,
            Some(Hit::Power) => Request::Power(!status.powered),
            Some(Hit::Scan) if !status.powered => return Outcome::Nothing,
            Some(Hit::Scan) => Request::Scan(!status.scanning),
            Some(Hit::Answer(answer)) => Request::Answer(answer),
            Some(Hit::Notices) => {
                self.notices = !self.notices;
                return Outcome::Notices(self.notices);
            }
            Some(Hit::Device(index)) => {
                let device = &self.devices[index];
                match action(device) {
                    Some(Action::Remove) => Request::Remove(device.address),
                    // One pairing at a time, with the radio on.
                    Some(Action::Pair) if status.powered && status.prompt.is_none() => Request::Pair { address: device.address, le: device.le },
                    _ => return Outcome::Nothing,
                }
            }
        };
        Outcome::Request(request)
    }

    /// A key: Enter answers yes and Escape no to a pairing that waits
    /// (Enter does not, when the number is typed on the device).
    pub fn key(&mut self, key: Key, _mods: Mods) -> Outcome {
        let Some(prompt) = &self.status.prompt else {
            return Outcome::Nothing;
        };
        match key {
            Key::Enter if !matches!(prompt, Prompt::Type { .. }) => Outcome::Request(Request::Answer(true)),
            Key::Escape => Outcome::Request(Request::Answer(false)),
            _ => Outcome::Nothing,
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top, width) = (self.left(), self.top(), self.width());
        p.utext(left, top, Section::Bluetooth.title(), theme::text(), true);
        p.utext(left, top + 18, &fit(Section::Bluetooth.summary(), width), theme::text_dim(), false);
        let status = &self.status;
        if !status.present {
            p.utext(left, top + 44, "No Bluetooth adapter was found.", theme::text(), false);
            p.utext(left, top + 62, &fit("Plug in a USB Bluetooth adapter to use Bluetooth keyboards and mice.", width), theme::text_dim(), false);
            return;
        }
        let adapter = if status.adapter.is_empty() { status.address.text() } else { format!("{} ({})", status.adapter, status.address.text()) };
        p.utext(left, top + 44, "Adapter", theme::text_dim(), false);
        p.utext(left + 80, top + 44, &fit(&adapter, width - 80), theme::text(), false);
        form::switch(p, self.power_rect(), status.powered, true, if status.powered { "On" } else { "Off" });
        form::button(p, self.scan_rect(), if status.scanning { "Stop" } else { "Scan" }, !status.scanning, status.powered);
        if status.scanning {
            let scan = self.scan_rect();
            let text = "Looking for devices...";
            p.utext(scan.left - 12 - glyphs::width(text), scan.top + (scan.height() - 13) / 2, text, theme::text_dim(), false);
        }
        if let Some(message) = &status.message {
            form::note(p, left, self.message_top(), width, message, false);
        }
        if let (Some(panel), Some(prompt)) = (self.prompt_rect(), &status.prompt) {
            theme::rounded_box(p, panel, 6, theme::raised(), theme::accent_strong());
            p.utext(panel.left + 12, panel.top + 10, "Pairing", theme::text(), true);
            p.utext(panel.left + 12, panel.top + 28, &fit(&prompt_text(prompt), panel.width() - 24), theme::text(), false);
            for &(label, answer) in prompt_buttons(prompt) {
                if let Some(button) = self.answer_rect(answer) {
                    form::button(p, button, label, answer || prompt_buttons(prompt).len() == 1, true);
                }
            }
        }
        form::switch(p, self.notices_rect(), self.notices, true, NOTICES);
        let list = self.list_top();
        p.utext(left, list, "Devices", theme::text(), true);
        if self.devices.is_empty() {
            let hint = if status.powered { "None yet: press Scan, and put the device in pairing mode." } else { "Turn Bluetooth on to find devices." };
            p.utext(left, list + 24, &fit(hint, width), theme::text_dim(), false);
            return;
        }
        for (index, device) in self.devices.iter().enumerate() {
            let Some(row) = self.row_rect(index) else {
                break;
            };
            theme::rounded_box(p, row, 4, theme::well(), theme::border());
            let text_width = row.width() - 24 - ACTION_W;
            icons::draw(p, &icons::builtin(kind_icon(device.kind)), row.left + 8, row.top + (row.height() - 16) / 2, 16, false);
            let text_width = text_width - 24;
            p.utext(row.left + 34, row.top + 4, &fit(&device_name(device), text_width), theme::text(), device.connected);
            let mut detail = format!("{} - {}", device.kind.label(), device_state(device));
            if let Some(battery) = battery_text(device) {
                detail = format!("{detail} - {battery}");
            }
            let colour = if battery_low(device) { theme::error() } else { theme::text_dim() };
            p.utext(row.left + 34, row.top + 20, &fit(&detail, text_width), colour, false);
            if let (Some(button), Some(action)) = (self.action_rect(index), action(device)) {
                let (label, enabled) = match action {
                    Action::Remove => ("Remove", true),
                    Action::Pair => ("Pair", status.powered && status.prompt.is_none()),
                };
                form::button(p, button, label, false, enabled);
            }
        }
        let hidden = self.devices.len().saturating_sub(self.visible_rows());
        if hidden > 0 {
            let more = format!("and {hidden} more {}", if hidden == 1 { "device" } else { "devices" });
            p.utext(left, self.list_top() + 24 + self.visible_rows() as i32 * ROW, &fit(&more, width), theme::text_dim(), false);
        }
    }
}

// ── The taskbar's icon ───────────────────────────────────────────────────

/// The hover target of the tray icon (`Shell::hover_target`).
pub const TRAY_HOVER: usize = usize::MAX - 16;

thread_local! {
    /// The adapter as last asked (for the taskbar, which asks often).
    static TRAY: std::cell::RefCell<Option<(std::time::Instant, Status)>> = const { std::cell::RefCell::new(None) };
}

fn tray_status() -> Status {
    let now = crate::shell::now();
    let fresh = TRAY.with(|t| t.borrow().as_ref().filter(|(at, _)| now.duration_since(*at) < std::time::Duration::from_secs(1)).map(|(_, s)| s.clone()));
    fresh.unwrap_or_else(|| {
        let status = bluetooth::status();
        TRAY.with(|t| *t.borrow_mut() = Some((now, status.clone())));
        status
    })
}

/// The adapter as the taskbar last asked (at most a second old).
pub(super) fn tray_status_now() -> Status {
    tray_status()
}

/// Forget the adapter asked about (after a request, and in tests).
pub fn forget_tray() {
    TRAY.with(|t| *t.borrow_mut() = None);
}

/// The icon's tip.
pub fn tray_tip() -> String {
    tip_of(&tray_status())
}

/// The tip for the adapter `status`: "Bluetooth: on, Keyboard and Mouse
/// connected".
pub fn tip_of(status: &Status) -> String {
    if !status.powered {
        return "Bluetooth: off".into();
    }
    let names: Vec<String> = status.devices.iter().filter(|d| d.connected).map(device_name).collect();
    match names.len() {
        0 => "Bluetooth: on".into(),
        1..=3 => format!("Bluetooth: on, {} connected", joined(&names)),
        n => format!("Bluetooth: on, {}, {} and {} more connected", names[0], names[1], n - 2),
    }
}

/// The icon for the adapter `status`, told apart by shape as well as
/// colour: the rune alone when off, on a blue oval when on, between two
/// dots when something is connected.
pub fn tray_icon(status: &Status) -> Builtin {
    match (status.powered, status.devices.iter().any(|d| d.connected)) {
        (false, _) => Builtin::BluetoothOff,
        (true, false) => Builtin::Bluetooth,
        (true, true) => Builtin::BluetoothConnected,
    }
}

// ── The shell's side ─────────────────────────────────────────────────────

impl Shell {
    /// Whether the taskbar shows the Bluetooth icon: with an adapter, on
    /// the desktop.
    pub(super) fn bluetooth_icon(&self) -> bool {
        self.login.is_none() && tray_status().present
    }

    /// The Bluetooth icon, after the update and network icons.
    pub(super) fn bluetooth_icon_rect(&self) -> Option<Rect> {
        if !self.bluetooth_icon() {
            return None;
        }
        let tray = self.tray_rect();
        let slot = self.chevron_slots() + i32::from(self.update_icon_rect().is_some()) + i32::from(self.network_icon_rect().is_some());
        Some(Rect::sized(tray.left + 6 + slot * TRAY_SLOT, tray.top + (tray.height() - 16) / 2, 16, 16))
    }

    pub(super) fn paint_bluetooth_icon(&self, p: &mut Painter<'_>) {
        if let Some(rect) = self.bluetooth_icon_rect() {
            icons::draw(p, &icons::builtin(tray_icon(&tray_status())), rect.left, rect.top, 16, false);
        }
    }

    /// The page, with the adapter as it is now.
    pub(super) fn show_bluetooth(&mut self) {
        let status = bluetooth::status();
        let notices = self.bt_notices_on();
        let window = self.settings.as_mut().expect("open");
        let content = window.content_rect();
        let page = window.bluetooth.get_or_insert_with(|| Page::new(content));
        page.notices = notices;
        page.show(status);
    }

    /// What the page asked for: sent to the adapter, then shown as it is.
    pub(super) fn bluetooth_outcome(&mut self, outcome: Outcome) {
        let request = match outcome {
            Outcome::Nothing => return,
            Outcome::Notices(on) => return self.set_bt_notices(on),
            Outcome::Request(request) => request,
        };
        self.bt_watch.asked(&request, crate::shell::now());
        bluetooth::request(request);
        forget_tray();
        let status = bluetooth::status();
        if let Some(page) = self.settings.as_mut().and_then(|w| w.bluetooth.as_mut()) {
            page.show(status);
        }
    }

    /// Time passed: the open page reads the adapter again (devices a scan
    /// finds, a pairing that asks). Returns whether it changed.
    pub(super) fn tick_bluetooth(&mut self) -> bool {
        let Some(page) = self.settings.as_mut().filter(|w| w.section == Section::Bluetooth).and_then(|w| w.bluetooth.as_mut()) else {
            return false;
        };
        if page.read_at.is_some_and(|at| crate::shell::now().saturating_duration_since(at) < REFRESH) {
            return false;
        }
        page.show(bluetooth::status())
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::platform::bluetooth::DeviceKind;

    fn center(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    fn device(last: u8, name: &str, kind: DeviceKind, paired: bool, connected: bool) -> DeviceStatus {
        DeviceStatus { address: Address([last, 0, 0, 0x1A, 0x7D, 0xDA]), le: last % 2 == 0, name: name.into(), kind, paired, connected, rssi: Some(-60), ..DeviceStatus::default() }
    }

    fn status() -> Status {
        Status {
            present: true,
            adapter: "Intel 8087:0026".into(),
            address: Address([1, 2, 3, 4, 5, 6]),
            powered: true,
            scanning: false,
            devices: vec![
                device(1, "Headphones", DeviceKind::Audio, false, false),
                device(2, "", DeviceKind::Mouse, false, false),
                device(3, "MX Keys", DeviceKind::Keyboard, true, true),
                device(4, "Pad", DeviceKind::Gamepad, true, false),
            ],
            prompt: None,
            message: None,
            failed: None,
        }
    }

    fn page(status: Status) -> Page {
        let mut page = Page::new(Rect::new(203, 33, 837, 557));
        page.show(status);
        page
    }

    fn click(page: &mut Page, rect: impl Fn(&Page) -> Option<Rect>) -> Outcome {
        let (x, y) = center(rect(page).expect("shown"));
        page.click(x, y)
    }

    fn paints(page: &Page) {
        let mut surface = crate::win32::gfx::Surface::new(840, 560, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None };
        page.paint(&mut p);
    }

    #[test]
    fn without_an_adapter_the_page_says_so_and_clicks_do_nothing() {
        let mut page = page(Status::default());
        paints(&page);
        for (x, y) in [center(page.power_rect()), center(page.scan_rect()), (page.rect.left + 100, page.rect.top + 200)] {
            assert_eq!(page.click(x, y), Outcome::Nothing);
        }
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Nothing);
    }

    #[test]
    fn paired_devices_come_first_then_those_otw_can_use() {
        let page = page(status());
        let titles: Vec<String> = page.devices.iter().map(|d| d.title()).collect();
        assert_eq!(titles, ["MX Keys", "Pad", "DA:7D:1A:00:00:02", "Headphones"]);
        let states: Vec<&str> = page.devices.iter().map(device_state).collect();
        assert_eq!(states, ["Connected", "Paired", "Not paired", "Not paired"]);
        assert_eq!(page.devices.iter().map(action).collect::<Vec<_>>(), [Some(Action::Remove), Some(Action::Remove), Some(Action::Pair), None]);
        // Headphones: OTW cannot use them, so no Pair button.
        assert!(page.action_rect(3).is_none());
        paints(&page);
    }

    #[test]
    fn the_buttons_ask_the_adapter() {
        let mut page = page(status());
        assert_eq!(click(&mut page, |p| Some(p.power_rect())), Outcome::Request(Request::Power(false)));
        assert_eq!(click(&mut page, |p| Some(p.scan_rect())), Outcome::Request(Request::Scan(true)));
        let mouse = page.devices[2].address;
        assert_eq!(click(&mut page, |p| p.action_rect(2)), Outcome::Request(Request::Pair { address: mouse, le: true }));
        let keys = page.devices[0].address;
        assert_eq!(click(&mut page, |p| p.action_rect(0)), Outcome::Request(Request::Remove(keys)));
        // Scanning: the button stops it.
        page.show(Status { scanning: true, ..status() });
        assert_eq!(click(&mut page, |p| Some(p.scan_rect())), Outcome::Request(Request::Scan(false)));
        paints(&page);
    }

    #[test]
    fn with_the_radio_off_it_can_only_be_turned_on_or_devices_removed() {
        let mut page = page(Status { powered: false, ..status() });
        assert_eq!(click(&mut page, |p| Some(p.power_rect())), Outcome::Request(Request::Power(true)));
        assert_eq!(click(&mut page, |p| Some(p.scan_rect())), Outcome::Nothing);
        assert_eq!(click(&mut page, |p| p.action_rect(2)), Outcome::Nothing);
        assert!(matches!(click(&mut page, |p| p.action_rect(1)), Outcome::Request(Request::Remove(_))));
        paints(&page);
    }

    #[test]
    fn passkeys_have_six_digits() {
        assert_eq!(passkey_text(42), "000042");
        assert_eq!(passkey_text(123456), "123456");
        assert_eq!(passkey_text(0), "000000");
    }

    #[test]
    fn a_number_to_compare_is_answered_yes_or_no() {
        let prompt = Prompt::Confirm { address: Address([2, 0, 0, 0x1A, 0x7D, 0xDA]), name: "Pad".into(), passkey: 4321 };
        let mut page = page(Status { prompt: Some(prompt.clone()), message: Some("Pairing with Pad".into()), ..status() });
        assert_eq!(prompt_text(&prompt), "Does Pad show 004321?");
        assert_eq!(click(&mut page, |p| p.answer_rect(true)), Outcome::Request(Request::Answer(true)));
        assert_eq!(click(&mut page, |p| p.answer_rect(false)), Outcome::Request(Request::Answer(false)));
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Request(Request::Answer(true)));
        assert_eq!(page.key(Key::Escape, Mods::default()), Outcome::Request(Request::Answer(false)));
        // No second pairing while one waits; the list moved down for the panel.
        assert_eq!(click(&mut page, |p| p.action_rect(2)), Outcome::Nothing);
        assert!(page.row_rect(0).unwrap().top > page.prompt_rect().unwrap().bottom);
        paints(&page);
    }

    #[test]
    fn a_number_to_type_on_the_keyboard_can_only_be_cancelled() {
        let prompt = Prompt::Type { address: Address([3, 0, 0, 0x1A, 0x7D, 0xDA]), name: String::new(), passkey: 987 };
        let mut page = page(Status { prompt: Some(prompt.clone()), ..status() });
        assert_eq!(prompt_text(&prompt), "Type 000987 on DA:7D:1A:00:00:03, then press Enter.");
        assert!(page.answer_rect(true).is_none());
        assert_eq!(click(&mut page, |p| p.answer_rect(false)), Outcome::Request(Request::Answer(false)));
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Nothing, "Enter is pressed on the device");
        assert_eq!(page.key(Key::Escape, Mods::default()), Outcome::Request(Request::Answer(false)));
        paints(&page);
    }

    #[test]
    fn a_device_without_a_display_is_paired_only_when_the_user_agrees() {
        let prompt = Prompt::Accept { address: Address([2, 0, 0, 0x1A, 0x7D, 0xDA]), name: "Mouse".into() };
        let mut page = page(Status { prompt: Some(prompt.clone()), ..status() });
        assert_eq!(prompt_text(&prompt), "Pair with Mouse?");
        assert_eq!(prompt_buttons(&prompt), &[("Pair", true), ("Cancel", false)]);
        assert_eq!(click(&mut page, |p| p.answer_rect(true)), Outcome::Request(Request::Answer(true)));
        assert_eq!(click(&mut page, |p| p.answer_rect(false)), Outcome::Request(Request::Answer(false)));
        paints(&page);
    }

    #[test]
    fn names_states_batteries_and_the_tip_are_in_words() {
        let mut unnamed = device(9, "", DeviceKind::Mouse, false, false);
        assert_eq!(device_name(&unnamed), "Unknown device (DA:7D:1A:00:00:09)");
        unnamed.connecting = true;
        assert_eq!(device_state(&unnamed), "Connecting…");
        assert_eq!(battery_text(&unnamed), None);
        unnamed.battery = Some(15);
        assert_eq!((battery_text(&unnamed).unwrap(), battery_low(&unnamed)), ("Battery 15 %".to_string(), false));
        unnamed.battery = Some(14);
        assert_eq!((battery_text(&unnamed).unwrap(), battery_low(&unnamed)), ("Battery low: 14 %".to_string(), true));
        assert_eq!(passkey_grouped(482913), "482 913");
        assert_eq!(joined(&[]), "");
        assert_eq!(joined(&["A".into(), "B".into(), "C".into()]), "A, B and C");
        // The tip and the icon: off, on, on with devices (by name).
        let off = Status { powered: false, ..status() };
        assert_eq!((tip_of(&off), tray_icon(&off)), ("Bluetooth: off".to_string(), Builtin::BluetoothOff));
        let mut on = status();
        on.devices.iter_mut().for_each(|d| d.connected = false);
        assert_eq!((tip_of(&on), tray_icon(&on)), ("Bluetooth: on".to_string(), Builtin::Bluetooth));
        assert_eq!((tip_of(&status()), tray_icon(&status())), ("Bluetooth: on, MX Keys connected".to_string(), Builtin::BluetoothConnected));
        on.devices.iter_mut().for_each(|d| d.connected = true);
        assert_eq!(tip_of(&on), "Bluetooth: on, Headphones, Unknown device (DA:7D:1A:00:00:02) and 2 more connected");
        // Found: the strongest first; paired: as the adapter keeps them.
        let mut found = status();
        found.devices[0].rssi = Some(-80);
        found.devices[1].rssi = Some(-40);
        found.devices[2].rssi = None;
        let order: Vec<String> = super::found(&found).iter().map(device_name).collect();
        assert_eq!(order, ["Unknown device (DA:7D:1A:00:00:02)", "Headphones"]);
        let order: Vec<String> = paired(&found).iter().map(device_name).collect();
        assert_eq!(order, ["MX Keys", "Pad"]);
    }

    #[test]
    fn the_page_shows_connecting_and_batteries_and_turns_notices_off() {
        let mut s = status();
        s.devices[2].battery = Some(5);
        s.devices[3].connecting = true;
        let mut page = page(s);
        assert_eq!(device_state(&page.devices[1]), "Connecting…");
        paints(&page);
        assert!(page.notices);
        assert_eq!(click(&mut page, |p| Some(p.notices_rect())), Outcome::Notices(false));
        assert!(!page.notices);
        assert_eq!(click(&mut page, |p| Some(p.notices_rect())), Outcome::Notices(true));
        // The devices stay above it.
        let last = page.row_rect(page.visible_rows().min(page.devices.len()) - 1).unwrap();
        assert!(last.bottom <= page.notices_rect().top);
    }

    #[test]
    fn many_devices_fit_the_page() {
        let mut many = status();
        many.devices = (0..40).map(|i| device(i, &format!("Mouse {i}"), DeviceKind::Mouse, false, false)).collect();
        let page = page(many);
        let shown = page.visible_rows();
        assert!(shown > 3 && shown < 40);
        assert!(page.row_rect(shown - 1).unwrap().bottom < page.rect.bottom);
        assert!(page.row_rect(shown).is_none());
        paints(&page);
    }
}
