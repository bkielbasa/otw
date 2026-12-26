//! SETUPAPI's `SetupDiGetDevicePropertyW` (#2261): a device's property
//! by its DEVPROPKEY, the unified form of
//! `SetupDiGetDeviceRegistryProperty` that programs since Windows Vista
//! use (a monitor's or a display adapter's description and IDs). OTW had
//! none, so a program importing it was stopped at its first call.
//!
//! What Windows answers, measured on GitHub's Windows Server 2025 and
//! 2022 runners, 32- and 64-bit (`scripts/windows-oracle/gui2261b.c`,
//! part `devprop`, of the Basic Display Driver and a monitor; replayed
//! by `devinfo_prop_tests` from `testdata/gui2261b-windows.txt`):
//!
//! - the device keys (`DEVPKEY_Device_*`, format
//!   `{a45c254e-df1c-4efd-8020-67d146a850e0}`) are the registry
//!   properties, each at the property's number plus 2: DeviceDesc 2,
//!   HardwareIds 3, CompatibleIds 4, Service 6, Class 9, ClassGuid 10,
//!   Driver 11, ConfigFlags 12, Manufacturer 13, FriendlyName 14,
//!   EnumeratorName 24, ... A string is DEVPROP_TYPE_STRING (0x12), a
//!   list of strings DEVPROP_TYPE_STRING_LIST (0x2012), a number
//!   DEVPROP_TYPE_UINT32 (7); the class GUID is a DEVPROP_TYPE_GUID
//!   (0xD), its 16 bytes, not text;
//! - `DEVPKEY_NAME` is the friendly name, or else the description;
//!   `DEVPKEY_Device_InstanceId` the instance ID in upper case;
//!   `DEVPKEY_Device_Parent` the parent's instance ID;
//! - a property the device lacks, and a key there is not:
//!   ERROR_NOT_FOUND, nothing written;
//! - too small a buffer, or none: ERROR_INSUFFICIENT_BUFFER with the
//!   type and the size needed given (a place for the size is optional),
//!   the buffer untouched;
//! - no place for the type: ERROR_INVALID_USER_BUFFER; flags other than
//!   0: ERROR_INVALID_FLAGS; a NULL or wrong SP_DEVINFO_DATA, or one of
//!   no device of the set: ERROR_INVALID_PARAMETER; what is no set:
//!   ERROR_INVALID_HANDLE; success sets the last error to 0. (No key at
//!   all faults on Windows.)
//!
//! OTW's display device has the monitor for a child
//! (`DEVPKEY_Device_Children`); the runners' Basic Display Driver had
//! none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::devnode::Device;

pub const ERROR_NOT_FOUND: u32 = 1168;
pub const DEVPROP_TYPE_UINT32: u32 = 0x07;
pub const DEVPROP_TYPE_GUID: u32 = 0x0D;
pub const DEVPROP_TYPE_STRING: u32 = 0x12;
pub const DEVPROP_TYPE_STRING_LIST: u32 = 0x2012;

/// The formats of the keys answered: the device's registry properties,
/// its name, its instance ID and its relations.
const DEVICE: &str = "{a45c254e-df1c-4efd-8020-67d146a850e0}";
const NAME: &str = "{b725f130-47ef-101a-a5f1-02608c9eebac}";
const INSTANCE: &str = "{78c34fc8-104a-4aca-9ea4-524d52996e57}";
const RELATIONS: &str = "{4340a6c5-93fa-4706-972c-7b648008a5a7}";

const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;
const REG_MULTI_SZ: u32 = 7;
const SPDRP_DEVICEDESC: u32 = 0;
const SPDRP_CLASSGUID: u32 = 8;
const SPDRP_FRIENDLYNAME: u32 = 12;

/// `text` and `ends` terminators as UTF-16 bytes.
fn wide(text: &str, ends: usize) -> Vec<u8> {
    text.encode_utf16().chain(core::iter::repeat_n(0, ends)).flat_map(u16::to_le_bytes).collect()
}

/// A device's property by its key (`format`, `pid`): its DEVPROPTYPE and
/// bytes, or None for one it lacks.
pub fn property(device: Device, format: [u8; 16], pid: u32) -> Option<(u32, Vec<u8>)> {
    let is = |text: &str| crate::win32::gpu::guid_bytes(text) == format;
    if is(DEVICE) {
        let registry = pid.checked_sub(2)?;
        let (kind, bytes) = device.property(registry)?;
        if registry == SPDRP_CLASSGUID {
            return Some((DEVPROP_TYPE_GUID, device.class().to_vec()));
        }
        let kind = match kind {
            REG_SZ => DEVPROP_TYPE_STRING,
            REG_MULTI_SZ => DEVPROP_TYPE_STRING_LIST,
            REG_DWORD => DEVPROP_TYPE_UINT32,
            _ => return None,
        };
        return Some((kind, bytes));
    }
    if is(NAME) && pid == 10 {
        let (_, bytes) = device.property(SPDRP_FRIENDLYNAME).or_else(|| device.property(SPDRP_DEVICEDESC))?;
        return Some((DEVPROP_TYPE_STRING, bytes));
    }
    if is(INSTANCE) && pid == 256 {
        return Some((DEVPROP_TYPE_STRING, wide(device.instance_id(), 1)));
    }
    if is(RELATIONS) {
        return match pid {
            8 => device.parent().map(|parent| (DEVPROP_TYPE_STRING, wide(parent.instance_id(), 1))),
            9 => device.child().map(|child| (DEVPROP_TYPE_STRING_LIST, wide(child.instance_id(), 2))),
            _ => None,
        };
    }
    None
}

#[cfg(test)]
#[path = "devinfo_prop_tests.rs"]
mod tests;
