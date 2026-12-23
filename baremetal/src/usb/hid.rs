//! USB HID keyboards, mice and tablets (class driver). Keyboards use the
//! boot protocol (an 8-byte report every keyboard has); mice and tablets
//! the report their report descriptor describes (wheel, absolute
//! coordinates), or a mouse's boot report when that cannot be read.
//!
//! Keys become set 1 scan codes and pointers PS/2-like moves, so that the
//! desktop takes USB and PS/2 input the same way. USB keyboards do not
//! repeat keys themselves: this does, as a PS/2 keyboard would. Pure logic
//! but for the requests (`Control`), which tests pretend.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use super::class::{Control, Function, InputEvent, UsbError};
use super::descriptor::{self, DeviceDescriptor, Endpoint, Interface, Setup};

pub const CLASS_HID: u8 = 3;

/// The interfaces this driver takes: HID ones with an interrupt endpoint
/// going in. Boot keyboards are keyboards; anything else is tried as a
/// pointer (its report descriptor says whether it is one).
pub fn probe(_device: &DeviceDescriptor, interface: &Interface) -> Option<Box<dyn Function>> {
    if interface.class != CLASS_HID || interface.alternate != 0 {
        return None;
    }
    let endpoint = *interface.endpoints.iter().find(|e| e.is_in() && e.transfer_type() == descriptor::INTERRUPT)?;
    if interface.subclass == 1 && interface.protocol == 1 {
        return Some(Box::new(Keyboard { interface: interface.number, endpoint, state: KeyboardState::default(), lights: None }));
    }
    if interface.protocol == 1 {
        return None; // a keyboard without the boot protocol: not yet
    }
    Some(Box::new(Pointer {
        interface: interface.number,
        endpoint,
        boot: interface.subclass == 1 && interface.protocol == 2,
        report_length: interface.hid_report_length,
        layout: None,
        buttons: 0,
    }))
}

// ── Keyboards ──

/// The set 1 scan code of a keyboard usage (HID usage page 7), and whether
/// it comes after an E0 prefix.
pub fn scan_code(usage: u8) -> Option<(u8, bool)> {
    const LETTERS: [u8; 26] = [
        0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18, 0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F,
        0x11, 0x2D, 0x15, 0x2C,
    ];
    let plain = |code| Some((code, false));
    let extended = |code| Some((code, true));
    match usage {
        0x04..=0x1D => plain(LETTERS[(usage - 0x04) as usize]),
        0x1E..=0x27 => plain(0x02 + (usage - 0x1E)), // 1..9, 0
        0x28 => plain(0x1C),                         // Enter
        0x29 => plain(0x01),                         // Escape
        0x2A => plain(0x0E),                         // Backspace
        0x2B => plain(0x0F),                         // Tab
        0x2C => plain(0x39),                         // Space
        0x2D => plain(0x0C),                         // - _
        0x2E => plain(0x0D),                         // = +
        0x2F => plain(0x1A),                         // [ {
        0x30 => plain(0x1B),                         // ] }
        0x31 | 0x32 => plain(0x2B),                  // \ | (and the non-US #)
        0x33 => plain(0x27),                         // ; :
        0x34 => plain(0x28),                         // ' "
        0x35 => plain(0x29),                         // ` ~
        0x36 => plain(0x33),                         // , <
        0x37 => plain(0x34),                         // . >
        0x38 => plain(0x35),                         // / ?
        0x39 => plain(0x3A),                         // Caps Lock
        0x3A..=0x43 => plain(0x3B + (usage - 0x3A)), // F1..F10
        0x44 => plain(0x57),                         // F11
        0x45 => plain(0x58),                         // F12
        0x46 => extended(0x37),                      // Print Screen
        0x47 => plain(0x46),                         // Scroll Lock
        0x49 => extended(0x52),                      // Insert
        0x4A => extended(0x47),                      // Home
        0x4B => extended(0x49),                      // Page Up
        0x4C => extended(0x53),                      // Delete
        0x4D => extended(0x4F),                      // End
        0x4E => extended(0x51),                      // Page Down
        0x4F => extended(0x4D),                      // Right
        0x50 => extended(0x4B),                      // Left
        0x51 => extended(0x50),                      // Down
        0x52 => extended(0x48),                      // Up
        0x53 => plain(0x45),                         // Num Lock
        0x54 => extended(0x35),                      // keypad /
        0x55 => plain(0x37),                         // keypad *
        0x56 => plain(0x4A),                         // keypad -
        0x57 => plain(0x4E),                         // keypad +
        0x58 => extended(0x1C),                      // keypad Enter
        0x59..=0x61 => plain([0x4F, 0x50, 0x51, 0x4B, 0x4C, 0x4D, 0x47, 0x48, 0x49][(usage - 0x59) as usize]),
        0x62 => plain(0x52),     // keypad 0
        0x63 => plain(0x53),     // keypad .
        0x64 => plain(0x56),     // the non-US \ |
        0x65 => extended(0x5D),  // Application (menu)
        0xE0 => plain(0x1D),     // left Ctrl
        0xE1 => plain(0x2A),     // left Shift
        0xE2 => plain(0x38),     // left Alt
        0xE3 => extended(0x5B),  // left logo
        0xE4 => extended(0x1D),  // right Ctrl
        0xE5 => plain(0x36),     // right Shift
        0xE6 => extended(0x38),  // right Alt
        0xE7 => extended(0x5C),  // right logo
        _ => None,               // Pause (no simple set 1 code), media keys...
    }
}

/// The scan code bytes of a key going down or up.
pub fn scan_bytes(usage: u8, down: bool, out: &mut Vec<InputEvent>) {
    if let Some((code, extended)) = scan_code(usage) {
        if extended {
            out.push(InputEvent::Scan(0xE0));
        }
        out.push(InputEvent::Scan(if down { code } else { code | 0x80 }));
    }
}

const CAPS_LOCK: u8 = 0x39;
const NUM_LOCK: u8 = 0x53;
const SCROLL_LOCK: u8 = 0x47;

fn is_modifier(usage: u8) -> bool {
    (0xE0..=0xE7).contains(&usage)
}

/// How long a key is held before it repeats, and then how often: what a
/// PS/2 keyboard does by default (the kernel does not change it), 500 ms
/// and 10.9 a second.
pub const REPEAT_DELAY_US: u64 = 500_000;
pub const REPEAT_INTERVAL_US: u64 = 91_743;

/// The key that repeats while held: the last one pressed (not modifiers
/// or locks), as on a PS/2 keyboard.
#[derive(Clone, Copy, Debug, Default)]
pub struct Repeat {
    key: Option<u8>,
    next_at: u64,
}

impl Repeat {
    pub fn press(&mut self, usage: u8, now_us: u64) {
        if is_modifier(usage) || matches!(usage, CAPS_LOCK | NUM_LOCK | SCROLL_LOCK) {
            return;
        }
        self.key = Some(usage);
        self.next_at = now_us + REPEAT_DELAY_US;
    }

    pub fn release(&mut self, usage: u8) {
        if self.key == Some(usage) {
            self.key = None;
        }
    }

    /// The key to repeat now, if it is time.
    pub fn due(&mut self, now_us: u64) -> Option<u8> {
        let key = self.key?;
        if now_us < self.next_at {
            return None;
        }
        // Behind (the kernel was busy): one repeat now, not a burst.
        self.next_at = (self.next_at + REPEAT_INTERVAL_US).max(now_us + REPEAT_INTERVAL_US / 2);
        Some(key)
    }
}

/// The lights every USB keyboard shows (bit 0 Num Lock, 1 Caps Lock, 2
/// Scroll Lock: the output report): the session's lock keys, which the
/// desktop follows from every keyboard (`keymap`).
static LIGHTS: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

pub fn set_lights(lights: u8) {
    LIGHTS.store(lights & 7, core::sync::atomic::Ordering::Release);
}

pub fn lights() -> u8 {
    LIGHTS.load(core::sync::atomic::Ordering::Acquire)
}

/// A keyboard's keys, from its boot reports.
#[derive(Clone, Debug, Default)]
pub struct KeyboardState {
    /// The usages held (modifiers first).
    held: Vec<u8>,
    pub repeat: Repeat,
}

impl KeyboardState {
    /// A boot report (modifier bits, a reserved byte, up to six keys): the
    /// keys that went up, then those that went down, as scan codes.
    pub fn report(&mut self, report: &[u8], now_us: u64, out: &mut Vec<InputEvent>) {
        if report.len() < 3 {
            return;
        }
        let keys = &report[2..report.len().min(8)];
        // Too many keys at once (or the keyboard's self test failed): the
        // report says nothing about which; keep what was.
        if keys.iter().any(|&k| (1..=3).contains(&k)) {
            return;
        }
        let mut now: Vec<u8> = (0..8).filter(|bit| report[0] & 1 << bit != 0).map(|bit| 0xE0 + bit).collect();
        for &key in keys {
            if key != 0 && !now.contains(&key) {
                now.push(key);
            }
        }
        for &usage in self.held.iter().rev().filter(|u| !now.contains(u)) {
            scan_bytes(usage, false, out);
            self.repeat.release(usage);
        }
        for &usage in now.iter().filter(|u| !self.held.contains(u)) {
            scan_bytes(usage, true, out);
            self.repeat.press(usage, now_us);
        }
        self.held = now;
    }

    /// The key held, again, when it is time.
    pub fn tick(&mut self, now_us: u64, out: &mut Vec<InputEvent>) {
        if let Some(usage) = self.repeat.due(now_us) {
            scan_bytes(usage, true, out);
        }
    }

    /// Every key up (the keyboard went away while keys were held).
    pub fn release_all(&mut self, out: &mut Vec<InputEvent>) {
        let report = [0u8; 8];
        self.report(&report, 0, out);
    }
}

struct Keyboard {
    interface: u8,
    endpoint: Endpoint,
    state: KeyboardState,
    /// The lights last set on the keyboard.
    lights: Option<u8>,
}

impl Function for Keyboard {
    fn name(&self) -> &'static str {
        "keyboard"
    }

    fn endpoints(&self) -> Vec<Endpoint> {
        vec![self.endpoint]
    }

    fn start(&mut self, control: &mut dyn Control) -> Result<(), UsbError> {
        control.control_out(Setup::set_protocol(self.interface, true), &[])?;
        // Reports only when something changes (repeat is the kernel's);
        // some keyboards refuse this, which is fine.
        let _ = control.control_out(Setup::set_idle(self.interface, 0), &[]);
        // Its lights as the session's are (at the next tick).
        self.lights = None;
        Ok(())
    }

    fn report(&mut self, _endpoint: u8, data: &[u8], now_us: u64, input: &mut Vec<InputEvent>) {
        self.state.report(data, now_us, input);
    }

    fn tick(&mut self, control: &mut dyn Control, now_us: u64, input: &mut Vec<InputEvent>) {
        self.state.tick(now_us, input);
        let lights = lights();
        if self.lights != Some(lights) {
            self.lights = Some(lights);
            let _ = control.control_out(Setup::set_output_report(self.interface, 1), &[lights]);
        }
    }

    fn removed(&mut self, input: &mut Vec<InputEvent>) {
        self.state.release_all(input);
    }
}

// ── Report descriptors (mice, tablets) ──

/// A value in a report: where (in bits, after any report ID byte), how
/// wide, and its logical range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub bit: u32,
    pub size: u8,
    pub min: i32,
    pub max: i32,
}

impl Field {
    fn read(&self, data: &[u8]) -> Option<i32> {
        if self.size == 0 || self.size > 32 || (self.bit + self.size as u32) as usize > data.len() * 8 {
            return None;
        }
        let mut value: u64 = 0;
        for i in 0..self.size as u32 {
            let bit = self.bit + i;
            if data[(bit / 8) as usize] & 1 << (bit % 8) != 0 {
                value |= 1 << i;
            }
        }
        // Signed when the range goes below zero.
        if self.min < 0 && value & 1 << (self.size - 1) != 0 {
            value |= !0u64 << self.size;
        }
        Some(value as i64 as i32)
    }
}

/// Where a pointing device's report keeps its buttons and axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerLayout {
    /// The report's ID byte (first), if reports have them.
    pub report_id: Option<u8>,
    /// The first button's bit, and how many buttons.
    pub buttons: Option<(u32, u8)>,
    pub x: Field,
    pub y: Field,
    pub wheel: Option<Field>,
    /// A horizontal wheel (consumer page AC Pan).
    pub pan: Option<Field>,
    /// X and Y are positions (a tablet, a touch screen), not moves.
    pub absolute: bool,
}

impl PointerLayout {
    /// A boot mouse report: buttons, then X and Y moves of a byte each.
    pub fn boot() -> Self {
        Self {
            report_id: None,
            buttons: Some((0, 3)),
            x: Field { bit: 8, size: 8, min: -127, max: 127 },
            y: Field { bit: 16, size: 8, min: -127, max: 127 },
            wheel: None,
            pan: None,
            absolute: false,
        }
    }

    /// From a report descriptor: the first report with X and Y (generic
    /// desktop usages) going in.
    pub fn parse(descriptor: &[u8]) -> Option<Self> {
        #[derive(Clone, Copy, Default)]
        struct Globals {
            page: u32,
            min: i32,
            max: i32,
            size: u32,
            count: u32,
            id: u8,
        }
        let mut globals = Globals::default();
        let mut stack: Vec<Globals> = Vec::new();
        let mut usages: Vec<u32> = Vec::new();
        let (mut usage_min, mut usage_max) = (None::<u32>, None::<u32>);
        // Bits so far in each report (by ID).
        let mut offsets: Vec<(u8, u32)> = Vec::new();
        let mut any_id = false;
        let (mut x, mut y, mut wheel, mut pan, mut buttons) = (None, None, None, None, None::<(u8, u32, u8)>);
        let mut absolute = false;
        let mut at = 0;
        while at < descriptor.len() {
            let prefix = descriptor[at];
            if prefix == 0xFE {
                // A long item: its size follows.
                let size = *descriptor.get(at + 1)? as usize;
                at += 3 + size;
                continue;
            }
            let size = [0, 1, 2, 4][(prefix & 3) as usize];
            let bytes = descriptor.get(at + 1..at + 1 + size)?;
            at += 1 + size;
            let unsigned = bytes.iter().rev().fold(0u32, |v, &b| v << 8 | b as u32);
            let signed = match size {
                1 => bytes[0] as i8 as i32,
                2 => i16::from_le_bytes([bytes[0], bytes[1]]) as i32,
                4 => unsigned as i32,
                _ => 0,
            };
            let (kind, tag) = ((prefix >> 2) & 3, prefix >> 4);
            match (kind, tag) {
                // Main items.
                (0, 0x8) => {
                    let id = globals.id;
                    let index = match offsets.iter().position(|(i, _)| *i == id) {
                        Some(index) => index,
                        None => {
                            offsets.push((id, 0));
                            offsets.len() - 1
                        }
                    };
                    let offset = &mut offsets[index].1;
                    let constant = unsigned & 1 != 0;
                    let variable = unsigned & 2 != 0;
                    let relative = unsigned & 4 != 0;
                    if !constant && variable {
                        for i in 0..globals.count {
                            let usage = if let (Some(first), Some(last)) = (usage_min, usage_max) {
                                Some((first + i).min(last))
                            } else {
                                usages.get(i as usize).or(usages.last()).copied()
                            };
                            let Some(usage) = usage else { continue };
                            let usage = if usage >> 16 == 0 { globals.page << 16 | usage } else { usage };
                            let field = Field { bit: *offset + i * globals.size, size: globals.size as u8, min: globals.min, max: globals.max };
                            let same_report = |other: Option<(u8, Field)>| other.is_none_or(|(o, _)| o == id);
                            match usage {
                                0x0001_0030 if x.is_none() => {
                                    x = Some((id, field));
                                    absolute = !relative;
                                }
                                0x0001_0031 if y.is_none() && same_report(x) => y = Some((id, field)),
                                0x0001_0038 if wheel.is_none() && same_report(x) => wheel = Some((id, field)),
                                0x000C_0238 if pan.is_none() && same_report(x) => pan = Some((id, field)),
                                0x0009_0001..=0x0009_0008 if globals.size == 1 => {
                                    buttons = match buttons {
                                        None => Some((id, field.bit, 1)),
                                        Some((bid, first, count)) if bid == id && first + count as u32 == field.bit => Some((bid, first, count + 1)),
                                        other => other,
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    *offset += globals.size * globals.count;
                    usages.clear();
                    (usage_min, usage_max) = (None, None);
                }
                // Output, feature, collection, end of collection.
                (0, _) => {
                    usages.clear();
                    (usage_min, usage_max) = (None, None);
                }
                // Global items.
                (1, 0x0) => globals.page = unsigned,
                (1, 0x1) => globals.min = signed,
                (1, 0x2) => {
                    // A maximum that reads below the minimum was meant
                    // unsigned (0xFF as 255).
                    globals.max = if signed < globals.min { unsigned as i32 } else { signed };
                }
                (1, 0x7) => globals.size = unsigned.min(32),
                (1, 0x8) => {
                    globals.id = unsigned as u8;
                    any_id = true;
                }
                (1, 0x9) => globals.count = unsigned.min(256),
                (1, 0xA) => stack.push(globals),
                (1, 0xB) => globals = stack.pop().unwrap_or(globals),
                // Local items.
                (2, 0x0) => usages.push(if size == 4 { unsigned } else { unsigned & 0xFFFF }),
                (2, 0x1) => usage_min = Some(unsigned),
                (2, 0x2) => usage_max = Some(unsigned),
                _ => {}
            }
        }
        let (id, x) = x?;
        let (_, y) = y?;
        // Only buttons in the same report count.
        let buttons = buttons.filter(|(bid, _, _)| *bid == id).map(|(_, bit, count)| (bit, count));
        // (A wheel or pan described before X is checked against X's report
        // here.)
        let same = |field: Option<(u8, Field)>| field.filter(|(i, _)| *i == id).map(|(_, f)| f);
        Some(Self { report_id: any_id.then_some(id), buttons, x, y, wheel: same(wheel), pan: same(pan), absolute })
    }

    /// A report's buttons, X, Y, wheel and pan, if it is the report
    /// described.
    pub fn decode(&self, report: &[u8]) -> Option<(u8, i32, i32, i32, i32)> {
        let data = match self.report_id {
            Some(id) => report.split_first().filter(|(first, _)| **first == id)?.1,
            None => report,
        };
        let buttons = match self.buttons {
            Some((bit, count)) => Field { bit, size: count, min: 0, max: 1 }.read(data)? as u8,
            None => 0,
        };
        let wheel = self.wheel.and_then(|w| w.read(data)).unwrap_or(0);
        let pan = self.pan.and_then(|p| p.read(data)).unwrap_or(0);
        Some((buttons, self.x.read(data)?, self.y.read(data)?, wheel, pan))
    }

    /// What a report says, for the desktop.
    pub fn event(&self, report: &[u8]) -> Option<InputEvent> {
        let (buttons, x, y, wheel, pan) = self.decode(report)?;
        let buttons = buttons & 7;
        if self.absolute {
            Some(InputEvent::Absolute { x: scale(x, self.x), y: scale(y, self.y), wheel, pan, buttons })
        } else {
            Some(InputEvent::Relative { dx: x, dy: y, wheel, pan, buttons })
        }
    }
}

/// A position in `field`'s range as 0..=0x7FFF.
fn scale(value: i32, field: Field) -> u16 {
    let span = (field.max as i64 - field.min as i64).max(1);
    ((value as i64 - field.min as i64).clamp(0, span) * 0x7FFF / span) as u16
}

struct Pointer {
    interface: u8,
    endpoint: Endpoint,
    /// A boot mouse (its boot report works when the report descriptor
    /// cannot be read).
    boot: bool,
    report_length: Option<u16>,
    layout: Option<PointerLayout>,
    buttons: u8,
}

impl Function for Pointer {
    fn name(&self) -> &'static str {
        match self.layout {
            Some(PointerLayout { absolute: true, .. }) => "tablet",
            _ => "mouse",
        }
    }

    fn endpoints(&self) -> Vec<Endpoint> {
        vec![self.endpoint]
    }

    fn start(&mut self, control: &mut dyn Control) -> Result<(), UsbError> {
        let length = self.report_length.unwrap_or(256).clamp(1, 1024);
        let mut descriptor = vec![0u8; length as usize];
        let parsed = control
            .control_in(Setup::get_interface_descriptor(descriptor::HID_REPORT, self.interface, length), &mut descriptor)
            .ok()
            .and_then(|n| PointerLayout::parse(&descriptor[..n.min(descriptor.len())]));
        match parsed {
            Some(layout) => {
                // Reports as described (a firmware may have left the boot
                // protocol on).
                if self.boot {
                    let _ = control.control_out(Setup::set_protocol(self.interface, false), &[]);
                }
                self.layout = Some(layout);
            }
            None if self.boot => {
                control.control_out(Setup::set_protocol(self.interface, true), &[])?;
                self.layout = Some(PointerLayout::boot());
            }
            None => return Err(UsbError::Unsupported),
        }
        let _ = control.control_out(Setup::set_idle(self.interface, 0), &[]);
        Ok(())
    }

    fn report(&mut self, _endpoint: u8, data: &[u8], _now_us: u64, input: &mut Vec<InputEvent>) {
        if let Some(event) = self.layout.and_then(|l| l.event(data)) {
            if let InputEvent::Relative { buttons, .. } | InputEvent::Absolute { buttons, .. } = event {
                self.buttons = buttons;
            }
            input.push(event);
        }
    }

    fn tick(&mut self, _control: &mut dyn Control, _now_us: u64, _input: &mut Vec<InputEvent>) {}

    fn removed(&mut self, input: &mut Vec<InputEvent>) {
        // Buttons held go up.
        if self.buttons != 0 {
            input.push(InputEvent::Relative { dx: 0, dy: 0, wheel: 0, pan: 0, buttons: 0 });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use InputEvent::Scan;

    fn keys(state: &mut KeyboardState, report: [u8; 8], now: u64) -> Vec<InputEvent> {
        let mut out = Vec::new();
        state.report(&report, now, &mut out);
        out
    }

    #[test]
    fn keys_become_set_1_scan_codes() {
        let mut state = KeyboardState::default();
        // a down, up.
        assert_eq!(keys(&mut state, [0, 0, 0x04, 0, 0, 0, 0, 0], 0), [Scan(0x1E)]);
        assert_eq!(keys(&mut state, [0; 8], 0), [Scan(0x9E)]);
        // Shift and A in one report: the shift first.
        assert_eq!(keys(&mut state, [0x02, 0, 0x04, 0, 0, 0, 0, 0], 0), [Scan(0x2A), Scan(0x1E)]);
        // Both up: the letter first.
        assert_eq!(keys(&mut state, [0; 8], 0), [Scan(0x9E), Scan(0xAA)]);
        // Arrows and the right Ctrl have E0 before them.
        assert_eq!(keys(&mut state, [0x10, 0, 0x52, 0, 0, 0, 0, 0], 0), [Scan(0xE0), Scan(0x1D), Scan(0xE0), Scan(0x48)]);
        assert_eq!(keys(&mut state, [0x10, 0, 0, 0, 0, 0, 0, 0], 0), [Scan(0xE0), Scan(0xC8)]);
        // A report that repeats what is held says nothing new.
        assert!(keys(&mut state, [0x10, 0, 0, 0, 0, 0, 0, 0], 0).is_empty());
    }

    #[test]
    fn a_rollover_report_changes_nothing() {
        let mut state = KeyboardState::default();
        keys(&mut state, [0, 0, 0x04, 0x05, 0, 0, 0, 0], 0);
        assert!(keys(&mut state, [0, 0, 1, 1, 1, 1, 1, 1], 0).is_empty());
        assert_eq!(keys(&mut state, [0, 0, 0x05, 0, 0, 0, 0, 0], 0), [Scan(0x9E)]);
    }

    #[test]
    fn every_key_the_desktop_maps_has_a_scan_code() {
        // Letters and digits.
        assert_eq!(scan_code(0x14), Some((0x10, false))); // q
        assert_eq!(scan_code(0x1D), Some((0x2C, false))); // z
        assert_eq!(scan_code(0x1E), Some((0x02, false))); // 1
        assert_eq!(scan_code(0x27), Some((0x0B, false))); // 0
        assert_eq!(scan_code(0x3A), Some((0x3B, false))); // F1
        assert_eq!(scan_code(0x43), Some((0x44, false))); // F10
        assert_eq!(scan_code(0x45), Some((0x58, false))); // F12
        assert_eq!(scan_code(0xE3), Some((0x5B, true))); // logo
        assert_eq!(scan_code(0x4C), Some((0x53, true))); // Delete
        assert_eq!(scan_code(0x59), Some((0x4F, false))); // keypad 1
        assert_eq!(scan_code(0x61), Some((0x49, false))); // keypad 9
        assert_eq!(scan_code(0x48), None); // Pause
        // No two usages give the same code (but the two backslashes).
        let mut seen = Vec::new();
        for usage in 0..=255u8 {
            if let Some(code) = scan_code(usage) {
                assert!(usage == 0x32 || !seen.contains(&code), "{usage:#x}");
                seen.push(code);
            }
        }
    }

    #[test]
    fn a_held_key_repeats_like_a_ps2_keyboard() {
        let mut state = KeyboardState::default();
        keys(&mut state, [0x02, 0, 0x04, 0, 0, 0, 0, 0], 1_000);
        let mut out = Vec::new();
        state.tick(1_000 + REPEAT_DELAY_US - 1, &mut out);
        assert!(out.is_empty());
        state.tick(1_000 + REPEAT_DELAY_US, &mut out);
        assert_eq!(out, [Scan(0x1E)], "only the letter, not the shift");
        out.clear();
        state.tick(1_000 + REPEAT_DELAY_US + REPEAT_INTERVAL_US - 1, &mut out);
        assert!(out.is_empty());
        state.tick(1_000 + REPEAT_DELAY_US + REPEAT_INTERVAL_US, &mut out);
        assert_eq!(out, [Scan(0x1E)]);
        // Long behind: one repeat, not a burst.
        out.clear();
        state.tick(10_000_000, &mut out);
        state.tick(10_000_001, &mut out);
        assert_eq!(out, [Scan(0x1E)]);
        // Another key takes over the repeat; letting it go ends it.
        keys(&mut state, [0x02, 0, 0x04, 0x05, 0, 0, 0, 0], 20_000_000);
        keys(&mut state, [0x02, 0, 0x04, 0, 0, 0, 0, 0], 20_000_001);
        out.clear();
        state.tick(30_000_000, &mut out);
        assert!(out.is_empty(), "the first key does not start again");
    }

    #[test]
    fn lock_keys_are_keys_like_the_others() {
        // The desktop toggles the locks (from any keyboard); here they are
        // scan codes, and do not repeat.
        let mut state = KeyboardState::default();
        assert_eq!(keys(&mut state, [0, 0, CAPS_LOCK, 0, 0, 0, 0, 0], 0), [Scan(0x3A)]);
        let mut out = Vec::new();
        state.tick(REPEAT_DELAY_US * 4, &mut out);
        assert!(out.is_empty());
        assert_eq!(keys(&mut state, [0, 0, NUM_LOCK, 0, 0, 0, 0, 0], 0), [Scan(0xBA), Scan(0x45)]);
    }

    /// A device that answers requests from a script, and remembers them.
    struct Pretend {
        sent: Vec<([u8; 8], Vec<u8>)>,
        report_descriptor: Option<Vec<u8>>,
        refuse_idle: bool,
    }

    impl Control for Pretend {
        fn control_in(&mut self, setup: Setup, buffer: &mut [u8]) -> Result<usize, UsbError> {
            self.sent.push((setup.bytes(), Vec::new()));
            let data = self.report_descriptor.as_ref().ok_or(UsbError::Stall)?;
            let n = data.len().min(buffer.len());
            buffer[..n].copy_from_slice(&data[..n]);
            Ok(n)
        }
        fn control_out(&mut self, setup: Setup, data: &[u8]) -> Result<(), UsbError> {
            self.sent.push((setup.bytes(), data.to_vec()));
            if self.refuse_idle && setup.request == 0x0A {
                return Err(UsbError::Stall);
            }
            Ok(())
        }
    }

    fn interface(subclass: u8, protocol: u8, report_length: Option<u16>) -> Interface {
        Interface {
            number: 0,
            alternate: 0,
            class: 3,
            subclass,
            protocol,
            endpoints: vec![Endpoint { address: 0x81, attributes: 3, max_packet: 8, interval: 10, ..Default::default() }],
            hid_report_length: report_length,
        }
    }

    fn device() -> DeviceDescriptor {
        DeviceDescriptor::parse(&[18, 1, 0, 2, 0, 0, 0, 8]).unwrap()
    }

    #[test]
    fn a_keyboard_starts_in_the_boot_protocol_and_sets_its_lights() {
        let mut keyboard = probe(&device(), &interface(1, 1, Some(63))).unwrap();
        assert_eq!(keyboard.name(), "keyboard");
        assert_eq!(keyboard.endpoints()[0].dci(), 3);
        let mut bus = Pretend { sent: Vec::new(), report_descriptor: None, refuse_idle: true };
        keyboard.start(&mut bus).expect("a keyboard refusing SET_IDLE still works");
        assert_eq!(bus.sent[0].0, Setup::set_protocol(0, true).bytes());
        // Its lights are set as the session's are, then when they change.
        let mut out = Vec::new();
        keyboard.tick(&mut bus, 0, &mut out);
        assert_eq!(bus.sent.last().unwrap(), &(Setup::set_output_report(0, 1).bytes(), vec![0]));
        keyboard.report(0x81, &[0, 0, CAPS_LOCK, 0, 0, 0, 0, 0], 0, &mut out);
        set_lights(2);
        keyboard.tick(&mut bus, 0, &mut out);
        assert_eq!(bus.sent.last().unwrap().1, vec![2], "Caps Lock's light on");
        let count = bus.sent.len();
        keyboard.tick(&mut bus, 1, &mut out);
        assert_eq!(bus.sent.len(), count, "no request without a change");
        set_lights(0);
        // Unplugged with Caps Lock held: it goes up.
        out.clear();
        keyboard.removed(&mut out);
        assert_eq!(out, [Scan(0xBA)]);
    }

    /// QEMU's usb-tablet: three buttons, absolute X and Y of 16 bits
    /// (0..0x7FFF), a wheel.
    pub const TABLET_REPORT_DESCRIPTOR: &[u8] = &[
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00, // generic desktop, mouse, pointer
        0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02, // 3 buttons
        0x95, 0x01, 0x75, 0x05, 0x81, 0x01, // padding
        0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x26, 0xFF, 0x7F, 0x35, 0x00, 0x46, 0xFF, 0x7F, 0x75, 0x10, 0x95, 0x02, 0x81,
        0x02, // X, Y
        0x05, 0x01, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x35, 0x00, 0x45, 0x00, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, // wheel
        0xC0, 0xC0,
    ];

    /// QEMU's usb-mouse: three buttons, relative X, Y and wheel of a byte.
    const MOUSE_REPORT_DESCRIPTOR: &[u8] = &[
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95,
        0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, 0x15, 0x81,
        0x25, 0x7F, 0x75, 0x08, 0x95, 0x03, 0x81, 0x06, 0xC0, 0xC0,
    ];

    #[test]
    fn a_tablets_report_descriptor() {
        let layout = PointerLayout::parse(TABLET_REPORT_DESCRIPTOR).unwrap();
        assert_eq!(layout.report_id, None);
        assert_eq!(layout.buttons, Some((0, 3)));
        assert_eq!(layout.x, Field { bit: 8, size: 16, min: 0, max: 0x7FFF });
        assert_eq!(layout.y.bit, 24);
        assert_eq!(layout.wheel, Some(Field { bit: 40, size: 8, min: -127, max: 127 }));
        assert!(layout.absolute);
        // Left button at the screen's middle.
        assert_eq!(layout.event(&[1, 0xFF, 0x3F, 0, 0x40, 0]), Some(InputEvent::Absolute { x: 0x3FFF, y: 0x4000, wheel: 0, pan: 0, buttons: 1 }));
        assert_eq!(layout.event(&[1, 0xFF]), None, "too short");
    }

    #[test]
    fn a_mouses_report_descriptor() {
        let layout = PointerLayout::parse(MOUSE_REPORT_DESCRIPTOR).unwrap();
        assert!(!layout.absolute);
        assert_eq!(layout.wheel.map(|w| w.bit), Some(24));
        assert_eq!(layout.event(&[2, 0xFB, 3, 0xFF]), Some(InputEvent::Relative { dx: -5, dy: 3, wheel: -1, pan: 0, buttons: 2 }));
        // The boot report reads the same first three bytes.
        assert_eq!(PointerLayout::boot().event(&[2, 0xFB, 3]), Some(InputEvent::Relative { dx: -5, dy: 3, wheel: 0, pan: 0, buttons: 2 }));
    }

    #[test]
    fn reports_with_ids_and_other_collections() {
        // Report 1 a keyboard's (constant here), report 2 a mouse with 5
        // buttons and 12-bit moves (as some wireless mice).
        let descriptor = [
            0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x01, 0x75, 0x08, 0x95, 0x08, 0x81, 0x01, 0xC0, // keyboard, report 1
            0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x02, 0x09, 0x01, 0xA1, 0x00, // mouse, report 2
            0x05, 0x09, 0x19, 0x01, 0x29, 0x05, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x05, 0x81, 0x02, 0x75, 0x03, 0x95, 0x01,
            0x81, 0x01, // 5 buttons, 3 bits padding
            0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x16, 0x01, 0xF8, 0x26, 0xFF, 0x07, 0x75, 0x0C, 0x95, 0x02, 0x81, 0x06, // X, Y
            0xC0, 0xC0,
        ];
        let layout = PointerLayout::parse(&descriptor).unwrap();
        assert_eq!(layout.report_id, Some(2));
        assert_eq!(layout.buttons, Some((0, 5)));
        assert_eq!(layout.x, Field { bit: 8, size: 12, min: -2047, max: 2047 });
        assert_eq!(layout.y.bit, 20);
        // X = -2 (0xFFE), Y = 3: bits 8.. of the data.
        assert_eq!(layout.decode(&[2, 0x11, 0xFE, 0x3F, 0x00]), Some((0x11, -2, 3, 0, 0)));
        assert_eq!(layout.decode(&[1, 0, 0, 0, 0]), None, "the keyboard's report");
        // Buttons past the third are not the desktop's.
        assert_eq!(layout.event(&[2, 0x11, 0, 0, 0]), Some(InputEvent::Relative { dx: 0, dy: 0, wheel: 0, pan: 0, buttons: 1 }));
    }

    #[test]
    fn a_horizontal_wheel() {
        // The mouse's descriptor with AC Pan (consumer page) after the
        // wheel, as many mice have.
        let mut descriptor = MOUSE_REPORT_DESCRIPTOR[..MOUSE_REPORT_DESCRIPTOR.len() - 2].to_vec();
        descriptor.extend_from_slice(&[0x05, 0x0C, 0x0A, 0x38, 0x02, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xC0, 0xC0]);
        let layout = PointerLayout::parse(&descriptor).unwrap();
        assert_eq!(layout.pan.map(|p| p.bit), Some(32));
        assert_eq!(layout.event(&[0, 0, 0, 1, 0xFE]), Some(InputEvent::Relative { dx: 0, dy: 0, wheel: 1, pan: -2, buttons: 0 }));
        // Reports without it read as no pan.
        assert_eq!(layout.decode(&[0, 0, 0, 1]), Some((0, 0, 0, 1, 0)));
    }

    #[test]
    fn no_pointer_in_a_descriptor() {
        assert_eq!(PointerLayout::parse(&[0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x75, 0x08, 0x95, 0x08, 0x81, 0x02, 0xC0]), None);
        assert_eq!(PointerLayout::parse(&[0x05]), None, "cut short");
        assert_eq!(PointerLayout::parse(&[]), None);
    }

    #[test]
    fn a_pointer_reads_its_report_descriptor_or_falls_back_to_boot() {
        // The tablet: report protocol, absolute.
        let mut tablet = probe(&device(), &interface(0, 2, Some(TABLET_REPORT_DESCRIPTOR.len() as u16))).unwrap();
        let mut bus = Pretend { sent: Vec::new(), report_descriptor: Some(TABLET_REPORT_DESCRIPTOR.to_vec()), refuse_idle: false };
        tablet.start(&mut bus).unwrap();
        assert_eq!(tablet.name(), "tablet");
        assert_eq!(bus.sent[0].0, Setup::get_interface_descriptor(0x22, 0, TABLET_REPORT_DESCRIPTOR.len() as u16).bytes());
        assert!(!bus.sent.iter().any(|(s, _)| s[1] == 0x0B), "no SET_PROTOCOL for a device without the boot protocol");
        let mut out = Vec::new();
        tablet.report(0x81, &[1, 0, 0, 0, 0, 0], 0, &mut out);
        assert_eq!(out, [InputEvent::Absolute { x: 0, y: 0, wheel: 0, pan: 0, buttons: 1 }]);
        // Unplugged with the button held: it goes up.
        out.clear();
        tablet.removed(&mut out);
        assert_eq!(out, [InputEvent::Relative { dx: 0, dy: 0, wheel: 0, pan: 0, buttons: 0 }]);

        // A boot mouse whose report descriptor cannot be read.
        let mut mouse = probe(&device(), &interface(1, 2, None)).unwrap();
        let mut bus = Pretend { sent: Vec::new(), report_descriptor: None, refuse_idle: false };
        mouse.start(&mut bus).unwrap();
        assert_eq!(mouse.name(), "mouse");
        assert!(bus.sent.iter().any(|(s, _)| *s == Setup::set_protocol(0, true).bytes()));
        let mut out = Vec::new();
        mouse.report(0x81, &[0, 1, 2], 0, &mut out);
        assert_eq!(out, [InputEvent::Relative { dx: 1, dy: 2, wheel: 0, pan: 0, buttons: 0 }]);
        // A boot mouse with a descriptor: put in the report protocol.
        let mut mouse = probe(&device(), &interface(1, 2, Some(MOUSE_REPORT_DESCRIPTOR.len() as u16))).unwrap();
        let mut bus = Pretend { sent: Vec::new(), report_descriptor: Some(MOUSE_REPORT_DESCRIPTOR.to_vec()), refuse_idle: false };
        mouse.start(&mut bus).unwrap();
        assert!(bus.sent.iter().any(|(s, _)| *s == Setup::set_protocol(0, false).bytes()));

        // Some other HID device, not a pointer: not taken.
        let mut other = probe(&device(), &interface(0, 0, Some(13))).unwrap();
        let descriptor = vec![0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02, 0xC0];
        let mut bus = Pretend { sent: Vec::new(), report_descriptor: Some(descriptor), refuse_idle: false };
        assert_eq!(other.start(&mut bus).err(), Some(UsbError::Unsupported));
    }

    #[test]
    fn what_the_driver_takes() {
        assert!(probe(&device(), &Interface { class: 8, ..interface(6, 0x50, None) }).is_none(), "mass storage");
        assert!(probe(&device(), &Interface { endpoints: Vec::new(), ..interface(1, 1, None) }).is_none(), "no endpoint");
        assert!(probe(&device(), &Interface { alternate: 1, ..interface(1, 1, None) }).is_none());
        assert!(probe(&device(), &interface(0, 1, None)).is_none(), "a keyboard without the boot protocol");
    }
}
