//! Bluetooth keyboards and mice: their input reports, whether they come
//! over classic Bluetooth (HIDP: a control and an interrupt channel) or
//! LE (HOGP: GATT notifications), become the same input as a USB or PS/2
//! device's (`usb::hid`: set 1 scan codes, pointer moves). Pure.

use alloc::vec::Vec;

use crate::usb::class::InputEvent;
use crate::usb::hid::{KeyboardState, PointerLayout};

/// A device's reports: which report is the keyboard's (boot layout:
/// modifiers, reserved, six keys) and which the pointer's.
#[derive(Clone, Debug)]
pub struct Reports {
    /// The keyboard's report ID (0: reports have no IDs).
    keyboard: Option<u8>,
    pointer: Option<PointerLayout>,
    /// Boot protocol: keyboard report 1, mouse report 2.
    boot: bool,
    state: KeyboardState,
    buttons: u8,
}

/// Boot protocol report IDs.
pub const BOOT_KEYBOARD: u8 = 1;
pub const BOOT_MOUSE: u8 = 2;

impl Reports {
    /// The boot protocol's reports (every Bluetooth keyboard and mouse
    /// has them).
    pub fn boot() -> Self {
        Self { keyboard: Some(BOOT_KEYBOARD), pointer: None, boot: true, state: KeyboardState::default(), buttons: 0 }
    }

    /// As a report descriptor describes them; None if it describes no
    /// keyboard and no pointer.
    pub fn from_descriptor(descriptor: &[u8]) -> Option<Self> {
        let keyboard = keyboard_report(descriptor);
        let pointer = PointerLayout::parse(descriptor);
        if keyboard.is_none() && pointer.is_none() {
            return None;
        }
        Some(Self { keyboard, pointer, boot: false, state: KeyboardState::default(), buttons: 0 })
    }

    pub fn is_boot(&self) -> bool {
        self.boot
    }

    #[cfg(test)]
    pub fn has_keyboard(&self) -> bool {
        self.keyboard.is_some()
    }

    #[cfg(test)]
    pub fn has_pointer(&self) -> bool {
        self.boot || self.pointer.is_some()
    }

    /// Whether reports start with an ID.
    pub fn numbered(&self) -> bool {
        self.boot || self.keyboard.is_some_and(|id| id != 0) || self.pointer.is_some_and(|p| p.report_id.is_some())
    }

    /// The keyboard's report ID, for its lights (an output report).
    pub fn keyboard_id(&self) -> Option<u8> {
        self.keyboard
    }

    /// An input report (with its ID first if reports are numbered).
    pub fn input(&mut self, report: &[u8], now_us: u64, out: &mut Vec<InputEvent>) {
        if self.boot {
            match report.split_first() {
                Some((&BOOT_KEYBOARD, keys)) => self.state.report(keys, now_us, out),
                Some((&BOOT_MOUSE, data)) => self.pointer_event(PointerLayout::boot().event(data), out),
                _ => {}
            }
            return;
        }
        match self.keyboard {
            Some(0) => {
                if let Some(pointer) = self.pointer {
                    // (Unnumbered: one of them only.)
                    let event = pointer.event(report);
                    return self.pointer_event(event, out);
                }
                return self.state.report(report, now_us, out);
            }
            Some(id) if report.first() == Some(&id) => return self.state.report(&report[1..], now_us, out),
            _ => {}
        }
        if let Some(pointer) = self.pointer {
            self.pointer_event(pointer.event(report), out);
        }
    }

    fn pointer_event(&mut self, event: Option<InputEvent>, out: &mut Vec<InputEvent>) {
        if let Some(event) = event {
            if let InputEvent::Relative { buttons, .. } | InputEvent::Absolute { buttons, .. } = event {
                self.buttons = buttons;
            }
            out.push(event);
        }
    }

    /// Timed work: key repeat.
    pub fn tick(&mut self, now_us: u64, out: &mut Vec<InputEvent>) {
        self.state.tick(now_us, out);
    }

    /// The device went away: whatever it held goes up.
    pub fn release_all(&mut self, out: &mut Vec<InputEvent>) {
        self.state.release_all(out);
        if self.buttons != 0 {
            self.buttons = 0;
            out.push(InputEvent::Relative { dx: 0, dy: 0, wheel: 0, pan: 0, buttons: 0 });
        }
    }
}

/// The report ID (0: none) of the keyboard a report descriptor describes:
/// the first input of key codes (usage page 7) in a keyboard
/// application collection. Bluetooth keyboards keep the boot layout in
/// their own report.
pub fn keyboard_report(descriptor: &[u8]) -> Option<u8> {
    let (mut page, mut id, mut usage) = (0u32, 0u8, None::<u32>);
    let mut depth = 0usize;
    let mut keyboard_at: Option<usize> = None;
    let mut stack: Vec<(u32, u8)> = Vec::new();
    let mut at = 0;
    while at < descriptor.len() {
        let prefix = descriptor[at];
        if prefix == 0xFE {
            at += 3 + *descriptor.get(at + 1)? as usize;
            continue;
        }
        let size = [0, 1, 2, 4][(prefix & 3) as usize];
        let bytes = descriptor.get(at + 1..at + 1 + size)?;
        at += 1 + size;
        let value = bytes.iter().rev().fold(0u32, |v, &b| v << 8 | b as u32);
        match prefix & 0xFC {
            // Usage page, report ID, push, pop.
            0x04 => page = value,
            0x84 => id = value as u8,
            0xA4 => stack.push((page, id)),
            0xB4 => (page, id) = stack.pop().unwrap_or((page, id)),
            // Usage.
            0x08 => usage = Some(if size == 4 { value } else { page << 16 | value }),
            // Collection: an application one of a keyboard (or keypad).
            0xA0 => {
                depth += 1;
                if keyboard_at.is_none() && value == 1 && matches!(usage, Some(0x0001_0006 | 0x0001_0007)) {
                    keyboard_at = Some(depth);
                }
                usage = None;
            }
            0xC0 => {
                if keyboard_at == Some(depth) {
                    keyboard_at = None;
                }
                depth = depth.saturating_sub(1);
            }
            // Input.
            0x80 => {
                if keyboard_at.is_some() && page == 7 {
                    return Some(id);
                }
                usage = None;
            }
            0x90 | 0xB0 => usage = None,
            _ => {}
        }
    }
    None
}

// ── Classic: HIDP ──

/// Message types (the header's high nibble).
const HANDSHAKE: u8 = 0x0;
const HID_CONTROL: u8 = 0x1;
const SET_PROTOCOL: u8 = 0x7;
const DATA: u8 = 0xA;

/// What a HIDP message means for the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message<'a> {
    /// An input report (with its ID).
    Input(&'a [u8]),
    /// The answer to a request (0: done).
    Handshake(u8),
    /// The device leaves for good (forget it).
    Unplug,
    Other,
}

pub fn parse(message: &[u8]) -> Message<'_> {
    let Some((&header, rest)) = message.split_first() else { return Message::Other };
    match (header >> 4, header & 0xF) {
        (DATA, 1) => Message::Input(rest),
        (HANDSHAKE, result) => Message::Handshake(result),
        (HID_CONTROL, 5) => Message::Unplug,
        _ => Message::Other,
    }
}

/// SET_PROTOCOL: boot or report.
pub fn set_protocol(boot: bool) -> [u8; 1] {
    [SET_PROTOCOL << 4 | !boot as u8]
}

/// An output report (on the interrupt channel): a keyboard's lights.
pub fn output_report(id: u8, data: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(2 + data.len());
    m.push(DATA << 4 | 2);
    if id != 0 {
        m.push(id);
    }
    m.extend_from_slice(data);
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use InputEvent::{Relative, Scan};

    /// A combo device: keyboard report 1 (boot layout), mouse report 2
    /// (buttons, 16-bit X and Y, a wheel).
    const COMBO: &[u8] = &[
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81,
        0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x02, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01,
        0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x16, 0x01, 0x80, 0x26,
        0xFF, 0x7F, 0x75, 0x10, 0x95, 0x02, 0x81, 0x06, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xC0, 0xC0,
    ];

    #[test]
    fn a_report_descriptor_names_the_keyboard_and_pointer_reports() {
        assert_eq!(keyboard_report(COMBO), Some(1));
        let mut reports = Reports::from_descriptor(COMBO).unwrap();
        assert!(reports.has_keyboard() && reports.has_pointer() && reports.numbered());
        let mut out = vec![];
        reports.input(&[1, 0, 0, 0x04, 0, 0, 0, 0, 0], 0, &mut out);
        assert_eq!(out, [Scan(0x1E)]);
        out.clear();
        reports.input(&[2, 0x01, 0x05, 0x00, 0xFE, 0xFF, 0x01], 0, &mut out);
        assert_eq!(out, [Relative { dx: 5, dy: -2, wheel: 1, pan: 0, buttons: 1 }]);
        // Gone with the button held: it goes up, and the key too.
        out.clear();
        reports.input(&[1, 0, 0, 0x04, 0, 0, 0, 0, 0], 0, &mut out);
        out.clear();
        reports.release_all(&mut out);
        assert_eq!(out, [Scan(0x9E), Relative { dx: 0, dy: 0, wheel: 0, pan: 0, buttons: 0 }]);
    }

    #[test]
    fn a_keyboard_without_report_ids() {
        let descriptor = &COMBO[..6].iter().chain(&COMBO[8..45]).copied().collect::<Vec<u8>>();
        assert_eq!(keyboard_report(descriptor), Some(0));
        let mut reports = Reports::from_descriptor(descriptor).unwrap();
        assert!(!reports.numbered());
        let mut out = vec![];
        reports.input(&[0x02, 0, 0x04, 0, 0, 0, 0, 0], 0, &mut out);
        assert_eq!(out, [Scan(0x2A), Scan(0x1E)]);
        // Nothing a host can use.
        assert!(Reports::from_descriptor(&[0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0xC0]).is_none());
    }

    #[test]
    fn boot_reports_are_keyboard_1_and_mouse_2() {
        let mut reports = Reports::boot();
        let mut out = vec![];
        reports.input(&[BOOT_KEYBOARD, 0, 0, 0x29, 0, 0, 0, 0, 0], 0, &mut out);
        assert_eq!(out, [Scan(0x01)]);
        out.clear();
        reports.input(&[BOOT_MOUSE, 0x02, 0xFF, 0x03], 0, &mut out);
        assert_eq!(out, [Relative { dx: -1, dy: 3, wheel: 0, pan: 0, buttons: 2 }]);
        // Keys held repeat.
        out.clear();
        reports.tick(crate::usb::hid::REPEAT_DELAY_US + 1, &mut out);
        assert_eq!(out, [Scan(0x01)]);
    }

    #[test]
    fn hidp_messages() {
        assert_eq!(parse(&[0xA1, 1, 2]), Message::Input(&[1, 2]));
        assert_eq!(parse(&[0x00]), Message::Handshake(0));
        assert_eq!(parse(&[0x15]), Message::Unplug);
        assert_eq!(parse(&[0xA2, 1]), Message::Other);
        assert_eq!(set_protocol(true), [0x70]);
        assert_eq!(set_protocol(false), [0x71]);
        assert_eq!(output_report(1, &[2]), [0xA2, 1, 2]);
        assert_eq!(output_report(0, &[2]), [0xA2, 2]);
    }
}
