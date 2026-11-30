//! The Bluetooth & devices page of the Settings window, and the taskbar's
//! Bluetooth icon. The page shows the adapter (or that there is none), its
//! radio, a scan, the devices it knows, and a pairing that waits for the
//! user (a number to compare or to type, or just "pair?"). It changes
//! nothing itself: what the user asks becomes a [`Request`] the shell
//! sends to the kernel's Bluetooth host, and the page shows the
//! [`Status`] the host reports, read again while the page is open.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::form::{self, BUTTON_H, SWITCH_H};
use super::icons::{self, Builtin};
use super::{bytes, fit, settings::Section, Key, Mods, Shell, TRAY_SLOT};
use crate::platform::bluetooth::{self, Address, DeviceStatus, Prompt, Request, Status};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// A device's row in the list.
const ROW: i32 = 40;
/// The pairing panel's height.
const PROMPT_H: i32 = 66;
const ACTION_W: i32 = 84;
/// How often the open page asks the adapter again.
const REFRESH: std::time::Duration = std::time::Duration::from_millis(250);

/// What a click or key asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Request(Request),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Power,
    Scan,
    /// The pairing panel's first button (Yes, Pair) or second (No, Cancel).
    Answer(bool),
    /// Device `index` (in the order shown)'s button: Pair or Remove.
    Device(usize),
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
    match (device.connected, device.paired) {
        (true, _) => "Connected",
        (false, true) => "Paired",
        (false, false) => "Not paired",
    }
}

/// The devices in the order the page lists them: paired first, then those
/// OTW can use, each group as the adapter gave it.
pub fn ordered(devices: &[DeviceStatus]) -> Vec<DeviceStatus> {
    let mut devices = devices.to_vec();
    devices.sort_by_key(|d| (!d.paired, !d.kind.supported()));
    devices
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
}

impl Page {
    pub fn new(rect: Rect) -> Self {
        Self { rect, status: Status::default(), devices: Vec::new(), read_at: None }
    }

    /// What the adapter says now. Returns whether anything changed.
    pub fn show(&mut self, status: Status) -> bool {
        self.read_at = Some(std::time::Instant::now());
        if status == self.status {
            return false;
        }
        self.devices = ordered(&status.devices);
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

    /// How many devices' rows fit.
    pub fn visible_rows(&self) -> usize {
        ((self.rect.bottom - 30 - (self.list_top() + 24)) / ROW).max(0) as usize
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
        p.fill(r, theme::SURFACE);
        let (left, top, width) = (self.left(), self.top(), self.width());
        p.text(left, top, &bytes(Section::Bluetooth.title()), theme::TEXT, true);
        p.text(left, top + 18, &fit(Section::Bluetooth.summary(), width), theme::TEXT_DIM, false);
        let status = &self.status;
        if !status.present {
            p.text(left, top + 44, b"No Bluetooth adapter was found.", theme::TEXT, false);
            p.text(left, top + 62, &fit("Plug in a USB Bluetooth adapter to use Bluetooth keyboards and mice.", width), theme::TEXT_DIM, false);
            return;
        }
        let adapter = if status.adapter.is_empty() { status.address.text() } else { format!("{} ({})", status.adapter, status.address.text()) };
        p.text(left, top + 44, b"Adapter", theme::TEXT_DIM, false);
        p.text(left + 80, top + 44, &fit(&adapter, width - 80), theme::TEXT, false);
        form::switch(p, self.power_rect(), status.powered, true, if status.powered { "On" } else { "Off" });
        form::button(p, self.scan_rect(), if status.scanning { "Stop" } else { "Scan" }, !status.scanning, status.powered);
        if status.scanning {
            let scan = self.scan_rect();
            let text = b"Looking for devices...";
            p.text(scan.left - 12 - crate::win32::user::text_width(text), scan.top + (scan.height() - 13) / 2, text, theme::TEXT_DIM, false);
        }
        if let Some(message) = &status.message {
            form::note(p, left, self.message_top(), width, message, false);
        }
        if let (Some(panel), Some(prompt)) = (self.prompt_rect(), &status.prompt) {
            theme::rounded_box(p, panel, 6, theme::RAISED, theme::ACCENT_STRONG);
            p.text(panel.left + 12, panel.top + 10, b"Pairing", theme::TEXT, true);
            p.text(panel.left + 12, panel.top + 28, &fit(&prompt_text(prompt), panel.width() - 24), theme::TEXT, false);
            for &(label, answer) in prompt_buttons(prompt) {
                if let Some(button) = self.answer_rect(answer) {
                    form::button(p, button, label, answer || prompt_buttons(prompt).len() == 1, true);
                }
            }
        }
        let list = self.list_top();
        p.text(left, list, b"Devices", theme::TEXT, true);
        if self.devices.is_empty() {
            let hint = if status.powered { "None yet: press Scan, and put the device in pairing mode." } else { "Turn Bluetooth on to find devices." };
            p.text(left, list + 24, &fit(hint, width), theme::TEXT_DIM, false);
            return;
        }
        for (index, device) in self.devices.iter().enumerate() {
            let Some(row) = self.row_rect(index) else {
                break;
            };
            theme::rounded_box(p, row, 4, theme::WELL, theme::BORDER);
            let text_width = row.width() - 24 - ACTION_W;
            p.text(row.left + 10, row.top + 4, &fit(&device.title(), text_width), theme::TEXT, device.connected);
            let detail = format!("{} - {}", device.kind.label(), device_state(device));
            p.text(row.left + 10, row.top + 20, &fit(&detail, text_width), theme::TEXT_DIM, false);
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
            p.text(left, self.list_top() + 24 + self.visible_rows() as i32 * ROW, &fit(&more, width), theme::TEXT_DIM, false);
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
    let now = std::time::Instant::now();
    let fresh = TRAY.with(|t| t.borrow().as_ref().filter(|(at, _)| now.duration_since(*at) < std::time::Duration::from_secs(1)).map(|(_, s)| s.clone()));
    fresh.unwrap_or_else(|| {
        let status = bluetooth::status();
        TRAY.with(|t| *t.borrow_mut() = Some((now, status.clone())));
        status
    })
}

/// Forget the adapter asked about (after a request, and in tests).
pub fn forget_tray() {
    TRAY.with(|t| *t.borrow_mut() = None);
}

/// The icon's tip.
pub fn tray_tip() -> String {
    let status = tray_status();
    if !status.powered {
        return "Bluetooth: off".into();
    }
    match status.devices.iter().filter(|d| d.connected).count() {
        0 => "Bluetooth: on".into(),
        1 => "Bluetooth: 1 device connected".into(),
        n => format!("Bluetooth: {n} devices connected"),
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
        let slot = i32::from(self.update_icon_rect().is_some()) + i32::from(self.network_icon_rect().is_some());
        Some(Rect::sized(tray.left + 6 + slot * TRAY_SLOT, tray.top + (tray.height() - 16) / 2, 16, 16))
    }

    pub(super) fn paint_bluetooth_icon(&self, p: &mut Painter<'_>) {
        if let Some(rect) = self.bluetooth_icon_rect() {
            icons::draw(p, &icons::builtin(Builtin::Bluetooth), rect.left, rect.top, 16, false);
        }
    }

    /// The page, with the adapter as it is now.
    pub(super) fn show_bluetooth(&mut self) {
        let status = bluetooth::status();
        let window = self.settings.as_mut().expect("open");
        let content = window.content_rect();
        window.bluetooth.get_or_insert_with(|| Page::new(content)).show(status);
    }

    /// What the page asked for: sent to the adapter, then shown as it is.
    pub(super) fn bluetooth_outcome(&mut self, outcome: Outcome) {
        let Outcome::Request(request) = outcome else {
            return;
        };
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
        if page.read_at.is_some_and(|at| at.elapsed() < REFRESH) {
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
        DeviceStatus { address: Address([last, 0, 0, 0x1A, 0x7D, 0xDA]), le: last % 2 == 0, name: name.into(), kind, paired, connected, rssi: Some(-60) }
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
        let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0 };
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
