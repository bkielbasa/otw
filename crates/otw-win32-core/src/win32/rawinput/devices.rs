//! The raw input devices: OTW's machine has one mouse and one keyboard
//! (GetRawInputDeviceList, GetRawInputDeviceInfoA/W), answered as Windows
//! answers for its own (`raw1612.c`, runs 51596692433, 51597695332:
//! Server 2025 and 2022 in Hyper-V, a HID mouse and a VMBus keyboard).
//! The names are OTW's own, in the shape Windows gives a PS/2 mouse's
//! and keyboard's interfaces (their device interface class GUIDs).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{RIM_TYPEKEYBOARD, RIM_TYPEMOUSE};

/// The devices' handles (RAWINPUTDEVICELIST.hDevice, a record's
/// hDevice for their own input).
pub const MOUSE: u32 = 0x0001_003B;
pub const KEYBOARD: u32 = 0x0001_003D;

/// GetRawInputDeviceInfo's commands.
pub const RIDI_PREPARSEDDATA: u32 = 0x2000_0005;
pub const RIDI_DEVICENAME: u32 = 0x2000_0007;
pub const RIDI_DEVICEINFO: u32 = 0x2000_000B;

/// The devices, in the order Windows lists them (the mouse first).
pub const DEVICES: [(u32, u32); 2] = [(MOUSE, RIM_TYPEMOUSE), (KEYBOARD, RIM_TYPEKEYBOARD)];

pub fn type_of(handle: u32) -> Option<u32> {
    DEVICES.iter().find(|d| d.0 == handle).map(|d| d.1)
}

/// The device's interface name.
pub fn name(handle: u32) -> &'static str {
    if handle == MOUSE {
        r"\\?\ACPI#PNP0F13#4&2f94427b&0#{378de44c-56ef-11d1-bc8c-00a0c91405dd}"
    } else {
        r"\\?\ACPI#PNP0303#4&2f94427b&0#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}"
    }
}

/// RIDI_DEVICENAME's size in characters: Windows counts two past the
/// name (102 characters: 104, 125: 127, both devices, both widths), and
/// the A form asks for twice that many bytes when asked with no buffer
/// (208) though it writes and returns the characters' count.
pub fn name_units(handle: u32) -> u32 {
    name(handle).len() as u32 + 2
}

/// RID_DEVICE_INFO (cbSize 32, dwType, then the device's): the mouse's
/// RID_DEVICE_INFO_MOUSE (dwId 0x100, its buttons, no sample rate, no
/// horizontal wheel), the keyboard's RID_DEVICE_INFO_KEYBOARD (type 0x51,
/// subtype 0, mode 1, 12 function keys, 3 indicators, 101 keys), as
/// Windows gave them. OTW's mouse has the three buttons
/// GetSystemMetrics(SM_CMOUSEBUTTONS) says (Windows' had 5).
pub fn info(handle: u32) -> [u8; 32] {
    let fields: [u32; 8] = if handle == MOUSE { [32, RIM_TYPEMOUSE, 0x100, 3, 0, 0, 0, 0] } else { [32, RIM_TYPEKEYBOARD, 0x51, 0, 1, 12, 3, 101] };
    let mut out = [0u8; 32];
    for (i, value) in fields.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    out
}
