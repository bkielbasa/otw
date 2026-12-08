//! The graphics adapter as Windows' device manager describes it (#192).
//!
//! OTW's Direct3D 11 device is a software one, as Windows' WARP, and DXGI
//! hands out one adapter: "Microsoft Basic Render Driver", PCI vendor
//! 0x1414 (Microsoft), device 0x8C (`d3d11::api::adapter_desc`). Programs
//! that check the graphics hardware before they use it look the adapter up
//! a second way too, and both must agree. Firefox's GfxInfo does:
//!
//! 1. `EnumDisplayDevicesW(NULL, i)` for the primary display device: its
//!    `DeviceID` (`PCI\VEN_1414&DEV_008C&...`, parsed for the vendor and
//!    device) and its `DeviceKey` (`\Registry\Machine\System\...\Video\
//!    {GUID}\0000`; a key outside `\Registry\Machine\` ends the lookup);
//! 2. `SetupDiGetClassDevsW(NULL, DeviceID, ...)`, `SetupDiEnumDeviceInfo`
//!    and `SetupDiGetDeviceRegistryPropertyW(SPDRP_DRIVER)` for the
//!    device's driver key, `{4d36e968-...}\0000` under
//!    `HKLM\System\CurrentControlSet\Control\Class`;
//! 3. that key's `DriverVersion` and `DriverDate`.
//!
//! With no device ID, the vendor is 0 and every feature that needs a
//! known configuration, Direct3D 11 compositing among them, is blocked
//! (`FEATURE_FAILURE_UNKNOWN_DEVICE_VENDOR`), and with no driver version
//! it is blocked as well (`FEATURE_FAILURE_EMPTY_DRIVER_VERSION`). Then
//! Firefox never creates a Direct3D 11 device, so it has no ANGLE and no
//! WebGL. This module is that one device, its properties and its
//! registry keys.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// PCI vendor: Microsoft.
pub const VENDOR: u32 = 0x1414;
/// PCI device: the Basic Render Driver (WARP).
pub const DEVICE: u32 = 0x8C;
/// What DXGI and the device manager call it.
pub const DESCRIPTION: &str = "Microsoft Basic Render Driver";
/// The device's instance ID, as `DISPLAY_DEVICE.DeviceID` gives it.
pub const DEVICE_ID: &str = r"PCI\VEN_1414&DEV_008C&SUBSYS_00000000&REV_00";
/// The display adapter class.
pub const DISPLAY_CLASS: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";
/// `SPDRP_DRIVER`: the driver key, relative to the Class key.
pub const DRIVER: &str = r"{4d36e968-e325-11ce-bfc1-08002be10318}\0000";
/// The driver's key (its version and date).
pub const CLASS_KEY: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0000";
/// The adapter's video key, which `DISPLAY_DEVICE.DeviceKey` names.
pub const VIDEO_KEY: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Video\{4F545700-0000-0000-0000-000000000000}\0000";
/// `DISPLAY_DEVICE.DeviceKey`: the video key as the kernel names it.
pub const DEVICE_KEY: &str = r"\Registry\Machine\System\CurrentControlSet\Control\Video\{4F545700-0000-0000-0000-000000000000}\0000";
/// The driver version (WARP's on Windows 10 22H2); Firefox blocks
/// Microsoft adapters with a driver older than 6.2 (RemoteFX).
pub const DRIVER_VERSION: &str = "10.0.19041.3636";
/// The driver date, month-day-year as the Class key keeps it.
pub const DRIVER_DATE: &str = "6-21-2006";

/// The registry values Windows keeps about the adapter: (key, name, value).
pub fn registry() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut values = Vec::new();
    for key in [CLASS_KEY, VIDEO_KEY] {
        values.extend([
            (key, "DriverDesc", DESCRIPTION),
            (key, "ProviderName", "Microsoft"),
            (key, "DriverVersion", DRIVER_VERSION),
            (key, "DriverDate", DRIVER_DATE),
            (key, "MatchingDeviceId", r"pci\ven_1414&dev_008c"),
        ]);
    }
    values
}

/// The device information set `SetupDiGetClassDevsW` hands out for the
/// adapter.
pub const DEVICE_SET: u32 = 0xD15A_0001;

/// Whether `SetupDiGetClassDevsW` with this enumerator (a device instance
/// ID, or `PCI`) and flags lists the adapter: devices, not interfaces
/// (`DIGCF_DEVICEINTERFACE`, 0x10), of the display class or of all
/// classes (`DIGCF_ALLCLASSES`, 4).
pub fn lists_adapter(class_is_display: bool, enumerator: Option<&str>, flags: u32) -> bool {
    if flags & 0x10 != 0 {
        return false;
    }
    if !class_is_display && flags & 4 == 0 {
        return false;
    }
    match enumerator {
        None => true,
        Some(name) => name.eq_ignore_ascii_case("PCI") || name.eq_ignore_ascii_case(DEVICE_ID),
    }
}

/// `SetupDiGetDeviceRegistryPropertyW`'s value for a property of the
/// adapter: (registry type, UTF-16 data with its terminators).
pub fn property(property: u32) -> Option<(u32, Vec<u8>)> {
    const REG_SZ: u32 = 1;
    const REG_MULTI_SZ: u32 = 7;
    let wide = |text: &str, extra: usize| -> Vec<u8> {
        text.encode_utf16().chain(std::iter::repeat_n(0, 1 + extra)).flat_map(u16::to_le_bytes).collect()
    };
    match property {
        // SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME
        0 | 12 => Some((REG_SZ, wide(DESCRIPTION, 0))),
        // SPDRP_HARDWAREID
        1 => Some((REG_MULTI_SZ, wide(r"PCI\VEN_1414&DEV_008C&SUBSYS_00000000&REV_00", 1))),
        // SPDRP_CLASS
        7 => Some((REG_SZ, wide("Display", 0))),
        // SPDRP_CLASSGUID
        8 => Some((REG_SZ, wide(DISPLAY_CLASS, 0))),
        // SPDRP_DRIVER
        9 => Some((REG_SZ, wide(DRIVER, 0))),
        // SPDRP_MFG
        11 => Some((REG_SZ, wide("Microsoft", 0))),
        _ => None,
    }
}

/// The display adapter class GUID's bytes, for SP_DEVINFO_DATA.ClassGuid.
pub fn class_guid() -> [u8; 16] {
    // {4d36e968-e325-11ce-bfc1-08002be10318}
    let mut guid = [0u8; 16];
    guid[0..4].copy_from_slice(&0x4d36_e968u32.to_le_bytes());
    guid[4..6].copy_from_slice(&0xe325u16.to_le_bytes());
    guid[6..8].copy_from_slice(&0x11ceu16.to_le_bytes());
    guid[8..16].copy_from_slice(&[0xbf, 0xc1, 0x08, 0x00, 0x2b, 0xe1, 0x03, 0x18]);
    guid
}

/// Firefox's parse of a device ID (`ParseIDFromDeviceID`): the hex digits
/// after `key`, or 0.
#[cfg(test)]
fn parse_id(device_id: &str, key: &str, length: usize) -> u32 {
    let upper = device_id.to_ascii_uppercase();
    upper
        .find(key)
        .and_then(|at| upper.get(at + key.len()..at + key.len() + length))
        .and_then(|digits| u32::from_str_radix(digits, 16).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_id_names_the_adapter_dxgi_describes() {
        // GfxInfo reads the vendor and device from the device ID; they
        // must be the ones DXGI_ADAPTER_DESC gives, a known vendor.
        assert_eq!(parse_id(DEVICE_ID, "VEN_", 4), VENDOR);
        assert_eq!(parse_id(DEVICE_ID, "&DEV_", 4), DEVICE);
        assert_eq!(parse_id(DEVICE_ID, "&SUBSYS_", 8), 0);
    }

    #[test]
    fn the_device_key_is_under_registry_machine_and_names_the_video_key() {
        let prefix = r"\Registry\Machine\";
        assert!(DEVICE_KEY.starts_with(prefix));
        let rest = &DEVICE_KEY[prefix.len()..];
        let video = VIDEO_KEY.strip_prefix(r"HKEY_LOCAL_MACHINE\").unwrap();
        assert!(rest.eq_ignore_ascii_case(video));
    }

    #[test]
    fn the_driver_key_is_under_the_class_key() {
        let class = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class\";
        assert_eq!(format!("{class}{DRIVER}"), CLASS_KEY);
        let (kind, data) = property(9).unwrap();
        assert_eq!(kind, 1);
        let units: Vec<u16> = data.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16(&units).unwrap(), format!("{DRIVER}\0"));
    }

    #[test]
    fn the_driver_version_is_four_numbers_and_new_enough() {
        // Firefox parses a.b.c.d and blocks Microsoft adapters older than
        // 6.2.0.0.
        let parts: Vec<u32> = DRIVER_VERSION.split('.').map(|p| p.parse().unwrap()).collect();
        assert_eq!(parts.len(), 4);
        assert!(parts[0] > 6);
        assert!(registry().iter().any(|(key, name, value)| *key == CLASS_KEY && *name == "DriverVersion" && *value == DRIVER_VERSION));
        assert!(registry().iter().any(|(key, name, _)| *key == CLASS_KEY && *name == "DriverDate"));
    }

    #[test]
    fn device_sets_list_the_adapter_for_devices_not_interfaces() {
        // GfxInfo: (NULL class, the device ID, DIGCF_PRESENT | PROFILE |
        // ALLCLASSES) finds it.
        assert!(lists_adapter(false, Some(DEVICE_ID), 0x2 | 0x8 | 0x4));
        assert!(lists_adapter(false, Some(&DEVICE_ID.to_ascii_lowercase()), 0x4));
        // The display class, all of it.
        assert!(lists_adapter(true, None, 0x2));
        // Its second-GPU search (display device interfaces) finds none.
        assert!(!lists_adapter(true, None, 0x2 | 0x10));
        // Another device, or another class.
        assert!(!lists_adapter(false, Some(r"USB\VID_1234&PID_5678"), 0x4));
        assert!(!lists_adapter(false, None, 0x2));
    }
}
