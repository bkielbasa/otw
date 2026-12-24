//! One raw input record (RAWINPUT) and how each producer makes it:
//! SendInput's INPUTs and the bare-metal desktop's mouse and keyboard
//! reports, as Windows Server 2025 and 2022 wrote them
//! (`scripts/windows-oracle/raw1612.c`, runs 51596692433 and
//! 51597695332, `testdata/raw1612-*-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{RIM_TYPEKEYBOARD, RIM_TYPEMOUSE};

/// RAWMOUSE.usFlags.
pub const MOUSE_MOVE_ABSOLUTE: u16 = 0x01;
pub const MOUSE_VIRTUAL_DESKTOP: u16 = 0x02;
/// RAWKEYBOARD.Flags.
pub const RI_KEY_BREAK: u16 = 0x01;
pub const RI_KEY_E0: u16 = 0x02;

/// What a record says of its device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Data {
    /// RAWMOUSE: usFlags, usButtonFlags, usButtonData, lLastX, lLastY,
    /// ulExtraInformation (ulRawButtons is 0: Windows' was for every
    /// record measured).
    Mouse { flags: u16, buttons: u16, data: u16, x: i32, y: i32, extra: u32 },
    /// RAWKEYBOARD: MakeCode, Flags, VKey, Message, ExtraInformation.
    Keyboard { make: u16, flags: u16, vkey: u16, message: u32, extra: u32 },
}

/// A RAWINPUT: its device's handle (0 for what a program typed with
/// SendInput, as Windows gives it), the header's wParam (RIM_INPUT 0 or
/// RIM_INPUTSINK 1) and its data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record {
    pub device: u32,
    pub wparam: u32,
    pub data: Data,
}

impl Record {
    pub fn kind(&self) -> u32 {
        match self.data {
            Data::Mouse { .. } => RIM_TYPEMOUSE,
            Data::Keyboard { .. } => RIM_TYPEKEYBOARD,
        }
    }

    /// Its size with a header of `header` bytes (RAWINPUTHEADER: 16 in a
    /// 32-bit layout, 24 in a 64-bit one): RAWMOUSE is 24 bytes,
    /// RAWKEYBOARD 16 in either.
    pub fn size(&self, header: u32) -> u32 {
        header + match self.data {
            Data::Mouse { .. } => 24,
            Data::Keyboard { .. } => 16,
        }
    }

    /// The RAWINPUTHEADER alone (dwType, dwSize, hDevice, wParam), the
    /// size it gives being the whole record's.
    pub fn header_bytes(&self, wide: bool) -> Vec<u8> {
        let header = if wide { 24 } else { 16 };
        let mut out = Vec::with_capacity(header as usize);
        out.extend_from_slice(&self.kind().to_le_bytes());
        out.extend_from_slice(&self.size(header).to_le_bytes());
        for value in [self.device, self.wparam] {
            if wide {
                out.extend_from_slice(&u64::from(value).to_le_bytes());
            } else {
                out.extend_from_slice(&value.to_le_bytes());
            }
        }
        out
    }

    /// The whole RAWINPUT, with a 64-bit header (`wide`) or a 32-bit one.
    pub fn bytes(&self, wide: bool) -> Vec<u8> {
        let mut out = self.header_bytes(wide);
        match self.data {
            Data::Mouse { flags, buttons, data, x, y, extra } => {
                out.extend_from_slice(&u32::from(flags).to_le_bytes());
                out.extend_from_slice(&buttons.to_le_bytes());
                out.extend_from_slice(&data.to_le_bytes());
                out.extend_from_slice(&0u32.to_le_bytes());
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
                out.extend_from_slice(&extra.to_le_bytes());
            }
            Data::Keyboard { make, flags, vkey, message, extra } => {
                out.extend_from_slice(&make.to_le_bytes());
                out.extend_from_slice(&flags.to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(&vkey.to_le_bytes());
                out.extend_from_slice(&message.to_le_bytes());
                out.extend_from_slice(&extra.to_le_bytes());
            }
        }
        out
    }
}

/// RI_MOUSE_* for MOUSEINPUT's dwFlags (and, for the X buttons, its
/// mouseData's XBUTTON1 or XBUTTON2): a press and a release in one
/// INPUT are one record with both bits (RIGHTDOWN | RIGHTUP: 0x0C).
pub fn mouse_button_flags(flags: u32, data: u32) -> u16 {
    let mut out = 0u16;
    for (bit, raw) in [(0x2u32, 0x1u16), (0x4, 0x2), (0x8, 0x4), (0x10, 0x8), (0x20, 0x10), (0x40, 0x20)] {
        if flags & bit != 0 {
            out |= raw;
        }
    }
    // MOUSEEVENTF_XDOWN, XUP: RI_MOUSE_BUTTON_4 (XBUTTON1), _5 (XBUTTON2).
    for (bit, x1, x2) in [(0x80u32, 0x40u16, 0x100u16), (0x100, 0x80, 0x200)] {
        if flags & bit != 0 {
            if data & 1 != 0 {
                out |= x1;
            }
            if data & 2 != 0 {
                out |= x2;
            }
        }
    }
    // MOUSEEVENTF_WHEEL, HWHEEL: RI_MOUSE_WHEEL, RI_MOUSE_HWHEEL.
    if flags & 0x800 != 0 {
        out |= 0x400;
    }
    if flags & 0x1000 != 0 {
        out |= 0x800;
    }
    out
}

/// The record of one MOUSEINPUT (dx, dy, mouseData, dwFlags,
/// dwExtraInfo): one for the whole INPUT, a move with a button too
/// (MOVE | LEFTDOWN: x and y and RI_MOUSE_LEFT_BUTTON_DOWN). dx and dy
/// as given (a relative move's are not the cursor's, which pointer
/// ballistics moved less); MOUSEEVENTF_ABSOLUTE's 0..65535 as given, with
/// MOUSE_MOVE_ABSOLUTE (and MOUSE_VIRTUAL_DESKTOP for
/// MOUSEEVENTF_VIRTUALDESK). None for an INPUT that does nothing.
pub fn from_mouse_input(dx: i32, dy: i32, data: u32, flags: u32, extra: u64) -> Option<Record> {
    let buttons = mouse_button_flags(flags, data);
    let moved = flags & 1 != 0;
    if !moved && buttons == 0 {
        return None;
    }
    let mut usflags = 0;
    if moved && flags & 0x8000 != 0 {
        usflags |= MOUSE_MOVE_ABSOLUTE;
        if flags & 0x4000 != 0 {
            usflags |= MOUSE_VIRTUAL_DESKTOP;
        }
    }
    let wheel = if flags & 0x1800 != 0 { data as u16 } else { 0 };
    let (x, y) = if moved { (dx, dy) } else { (0, 0) };
    Some(Record { device: 0, wparam: 0, data: Data::Mouse { flags: usflags, buttons, data: wheel, x, y, extra: extra as u32 } })
}

/// The record of a key: the scan code as given (SendInput's wScan, 0
/// when it gave none: Windows does not look the key's own up), RI_KEY_E0
/// for an extended key, RI_KEY_BREAK for a release, the key without its
/// side (VK_RCONTROL is VK_CONTROL) and the window message it makes.
pub fn from_key(make: u16, extended: bool, released: bool, vk: u32, message: u32, extra: u64, device: u32) -> Record {
    let mut flags = 0;
    if released {
        flags |= RI_KEY_BREAK;
    }
    if extended {
        flags |= RI_KEY_E0;
    }
    let vkey = crate::win32::keystate::generic(vk & 0xFF) as u16;
    Record { device, wparam: 0, data: Data::Keyboard { make, flags, vkey, message, extra: extra as u32 } }
}

/// The record of one report of the desktop's mouse (its device's): moved
/// by (dx, dy), `changed` buttons (bit 0 left, 1 right, 2 middle) now
/// `now`, the wheel turned `wheel` notches away from the user and `pan`
/// to the right. A report that moved nothing and changed nothing is no
/// record; a wheel and a pan in one report are two (one RAWMOUSE has one
/// button data).
pub fn from_mouse_report(device: u32, (dx, dy): (i32, i32), changed: u8, now: u8, wheel: i32, pan: i32) -> Vec<Record> {
    let mut buttons = 0u16;
    for (bit, down, up) in [(1u8, 0x1u16, 0x2u16), (2, 0x4, 0x8), (4, 0x10, 0x20)] {
        if changed & bit != 0 {
            buttons |= if now & bit != 0 { down } else { up };
        }
    }
    let mut records = Vec::new();
    let mouse = |buttons: u16, data: i32, (x, y): (i32, i32)| Record {
        device,
        wparam: 0,
        data: Data::Mouse { flags: 0, buttons, data: (data * 120).clamp(-32768, 32767) as i16 as u16, x, y, extra: 0 },
    };
    if (dx, dy) != (0, 0) || buttons != 0 || wheel != 0 {
        records.push(mouse(buttons | if wheel != 0 { 0x400 } else { 0 }, wheel, (dx, dy)));
    }
    if pan != 0 {
        records.push(mouse(0x800, pan, (0, 0)));
    }
    records
}
