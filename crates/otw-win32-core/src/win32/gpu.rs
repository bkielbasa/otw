//! The graphics adapters as Windows' device manager describes them (#192,
//! #1799).
//!
//! OTW has no GPU driver: it draws on the firmware's frame buffer, and
//! its Direct3D 11 device is a software one. That is a Windows machine
//! without a display driver, which has two devices for it (measured on
//! GitHub's Windows Server 2022 and 2025 runners, which have no GPU,
//! scripts/windows-oracle/gpu1799.c):
//!
//! - the screen's: "Microsoft Basic Display Driver", the System-class
//!   device `ROOT\BASICDISPLAY\0000`, hardware ID `ROOT\BasicDisplay`,
//!   service BasicDisplay, manufacturer "(Standard display types)". The
//!   runners' screen is a Hyper-V one, so their primary display device is
//!   "Microsoft Hyper-V Video": `EnumDisplayDevicesW` gives that device's
//!   `DriverDesc` as `DeviceString` and its first hardware ID as
//!   `DeviceID`. OTW's screen is the Basic Display Driver's, so those are
//!   its own;
//! - the renderer's: "Microsoft Basic Render Driver" (`ROOT\BASICRENDER\
//!   0000`, System class), which DXGI hands out as adapter 0, PCI vendor
//!   0x1414 (Microsoft), device 0x8C (`d3d11::api::adapter_desc`). It is
//!   never a display device.
//!
//! Programs that pick hardware or software drawing look at the display
//! device. Firefox's GfxInfo does:
//!
//! 1. `EnumDisplayDevicesW(NULL, i)` for the primary display device: its
//!    `DeviceID`, parsed for the vendor and device, and its `DeviceKey`
//!    (`\Registry\Machine\System\...\Video\{GUID}\0000`; a key outside
//!    `\Registry\Machine\` ends the lookup);
//! 2. `SetupDiGetClassDevsW(NULL, DeviceID, ...)`, `SetupDiEnumDeviceInfo`
//!    and `SetupDiGetDeviceRegistryPropertyW(SPDRP_DRIVER)` (`devinfo`) for the
//!    device's driver key under `HKLM\System\CurrentControlSet\Control\
//!    Class`;
//! 3. that key's `DriverVersion` and `DriverDate`.
//!
//! On the Basic Display Driver (whose ID it reads as vendor 0xBA, its
//! "Microsoft Basic" vendor) it blocks hardware WebRender and Direct3D 11
//! compositing and draws with its own software renderer, as on a Windows
//! machine without a GPU driver; WebGL still gets a WARP Direct3D 11
//! device through ANGLE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The renderer's PCI vendor, as DXGI gives it: Microsoft.
pub const VENDOR: u32 = 0x1414;
/// The renderer's PCI device: the Basic Render Driver (WARP).
pub const DEVICE: u32 = 0x8C;
/// What DXGI calls the renderer.
pub const DESCRIPTION: &str = "Microsoft Basic Render Driver";
/// The display device's name, `DISPLAY_DEVICE.DeviceString` (its driver
/// key's `DriverDesc`).
pub const DISPLAY_DESCRIPTION: &str = "Microsoft Basic Display Driver";
/// The display adapter's LUID, the same for the whole run: DXGI's adapter
/// 0 and the display configuration's paths (`nt6::dispconfig`) carry it,
/// so a program matching the two (Chromium's colour spaces) finds one
/// adapter. (Windows hands its adapters LUIDs at boot; its
/// AllocateLocallyUniqueId's, from 0x10000 in OTW, never meet it.)
pub const DISPLAY_LUID: u64 = 0x4F_5457;
/// The adapters DXGI lists: 0 the display's, 1 the software one (#1821).
pub const ADAPTERS: u32 = 2;

/// The LUID of the adapter DXGI lists as `index`: distinct and the same
/// for the whole run; the display one's is [`DISPLAY_LUID`].
pub fn adapter_luid(index: u32) -> u64 {
    DISPLAY_LUID + u64::from(index)
}

/// The adapter with the LUID `luid`, as DXGI lists them.
pub fn adapter_of(luid: u64) -> Option<u32> {
    (0..ADAPTERS).find(|&index| adapter_luid(index) == luid)
}

/// The adapters' shared system memory: half the memory, as Windows
/// reports it for its Basic Render Driver (8587180032 of 16 GB, #1821).
pub fn shared_memory(total: Option<u64>) -> u64 {
    total.unwrap_or(2 << 30) / 2
}

/// The display device's ID, as `DISPLAY_DEVICE.DeviceID` gives it: its
/// first hardware ID.
pub const DEVICE_ID: &str = r"ROOT\BasicDisplay";
/// The display device's instance ID.
pub const INSTANCE_ID: &str = r"ROOT\BASICDISPLAY\0000";
/// The display adapter class.
pub const DISPLAY_CLASS: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";
/// The system device class, the Basic Display Driver's.
pub const SYSTEM_CLASS: &str = "{4d36e97d-e325-11ce-bfc1-08002be10318}";
/// `SPDRP_DRIVER`: the driver key, relative to the Class key (the index
/// the runners gave it).
pub const DRIVER: &str = r"{4d36e97d-e325-11ce-bfc1-08002be10318}\0022";
/// The driver's key (its version and date).
pub const CLASS_KEY: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class\{4d36e97d-e325-11ce-bfc1-08002be10318}\0022";
/// The adapter's video key, which `DISPLAY_DEVICE.DeviceKey` names.
pub const VIDEO_KEY: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Video\{4F545700-0000-0000-0000-000000000000}\0000";
/// `DISPLAY_DEVICE.DeviceKey`: the video key as the kernel names it.
pub const DEVICE_KEY: &str = r"\Registry\Machine\System\CurrentControlSet\Control\Video\{4F545700-0000-0000-0000-000000000000}\0000";
/// The driver version: 10.0, the build, a revision (Windows 10 22H2's
/// drivers carry 19041; the runners had 10.0.20348.6016 and
/// 10.0.26100.34029).
pub const DRIVER_VERSION: &str = "10.0.19041.3636";
/// The driver date, month-day-year as the Class key keeps it (the
/// runners' inbox drivers all say 6-21-2006).
pub const DRIVER_DATE: &str = "6-21-2006";
/// `SPDRP_MFG`.
pub const MANUFACTURER: &str = "(Standard display types)";

/// The registry values Windows keeps about the display device: (key,
/// name, value).
pub fn registry() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut values = Vec::new();
    for key in [CLASS_KEY, VIDEO_KEY] {
        values.extend([
            (key, "DriverDesc", DISPLAY_DESCRIPTION),
            (key, "ProviderName", "Microsoft"),
            (key, "DriverVersion", DRIVER_VERSION),
            (key, "DriverDate", DRIVER_DATE),
            (key, "MatchingDeviceId", DEVICE_ID),
        ]);
    }
    values.push((CLASS_KEY, "InfPath", "basicdisplay.inf"));
    values
}

/// Whether `SetupDiGetClassDevsW` with this class, enumerator (`ROOT` or
/// the hardware ID; an instance ID is no enumerator, #2071) and flags
/// lists the display
/// device: devices, not interfaces (`DIGCF_DEVICEINTERFACE`, 0x10), of
/// its class (System), of all classes (`DIGCF_ALLCLASSES`, 4) or of the
/// display class (it is the one device OTW's screen has; not measured
/// with the Basic Display Driver on the screen).
pub fn lists_adapter(class: Option<[u8; 16]>, enumerator: Option<&str>, flags: u32) -> bool {
    if flags & 0x10 != 0 {
        return false;
    }
    let class_lists = class.is_some_and(|guid| guid == class_guid() || guid == guid_bytes(DISPLAY_CLASS));
    if !class_lists && flags & 4 == 0 {
        return false;
    }
    match enumerator {
        None => true,
        Some(name) => ["ROOT", DEVICE_ID].iter().any(|known| name.eq_ignore_ascii_case(known)),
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
        // SPDRP_DEVICEDESC (the runners have no friendly name for it)
        0 => Some((REG_SZ, wide(DISPLAY_DESCRIPTION, 0))),
        // SPDRP_HARDWAREID
        1 => Some((REG_MULTI_SZ, wide(DEVICE_ID, 1))),
        // SPDRP_SERVICE
        4 => Some((REG_SZ, wide("BasicDisplay", 0))),
        // SPDRP_CLASS
        7 => Some((REG_SZ, wide("System", 0))),
        // SPDRP_CLASSGUID
        8 => Some((REG_SZ, wide(SYSTEM_CLASS, 0))),
        // SPDRP_DRIVER
        9 => Some((REG_SZ, wide(DRIVER, 0))),
        // SPDRP_MFG
        11 => Some((REG_SZ, wide(MANUFACTURER, 0))),
        _ => None,
    }
}

/// A `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}` GUID's bytes.
pub fn guid_bytes(text: &str) -> [u8; 16] {
    let hex: String = text.chars().filter(char::is_ascii_hexdigit).collect();
    let field = |from: usize, digits: usize| hex.get(from..from + digits).and_then(|d| u32::from_str_radix(d, 16).ok()).unwrap_or(0);
    let mut guid = [0u8; 16];
    guid[0..4].copy_from_slice(&field(0, 8).to_le_bytes());
    guid[4..6].copy_from_slice(&(field(8, 4) as u16).to_le_bytes());
    guid[6..8].copy_from_slice(&(field(12, 4) as u16).to_le_bytes());
    for (i, byte) in guid[8..16].iter_mut().enumerate() {
        *byte = field(16 + 2 * i, 2) as u8;
    }
    guid
}

/// The display device's class GUID's bytes (System), for
/// SP_DEVINFO_DATA.ClassGuid.
pub fn class_guid() -> [u8; 16] {
    guid_bytes(SYSTEM_CLASS)
}

/// Firefox's parse of a device ID (`ParseIDFromDeviceID`): the text after
/// `key` cut to `length` characters (the whole ID without `key`), read as
/// its string class reads hex: characters before the first hex digit
/// skipped, the digits up to the first other character.
#[cfg(test)]
fn parse_id(device_id: &str, key: &str, length: usize) -> u32 {
    let upper = device_id.to_ascii_uppercase();
    let text: String = match upper.find(key) {
        Some(at) => upper[at + key.len()..].chars().take(length).collect(),
        None => upper,
    };
    let digits: String = text.chars().skip_while(|c| !c.is_ascii_hexdigit()).take_while(char::is_ascii_hexdigit).collect();
    u32::from_str_radix(&digits, 16).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_display_device_is_the_basic_display_driver_firefox_reads_as_vendor_0xba() {
        // GfxInfo reads the vendor and device from the display device's ID.
        // A runner's Hyper-V one (VMBUS\{da0a7802-...}) reads as 0xB, the
        // Basic Display Driver's as 0xBA: Firefox's "Microsoft Basic"
        // vendor, not the Microsoft 0x1414 it lets draw with Direct3D.
        assert_eq!(parse_id(r"VMBUS\{da0a7802-e377-4aac-8e77-0558eb1073f8}", "VEN_", 4), 0xB);
        assert_eq!(parse_id(DEVICE_ID, "VEN_", 4), 0xBA);
        assert_eq!(parse_id(DEVICE_ID, "&DEV_", 4), 0xBA);
        assert_ne!(parse_id(DEVICE_ID, "VEN_", 4), VENDOR);
        // The renderer DXGI names is the Basic Render Driver, as on the
        // runners: adapter 0, "Microsoft Basic Render Driver", 0x1414/0x8C.
        assert_eq!((DESCRIPTION, VENDOR, DEVICE), ("Microsoft Basic Render Driver", 0x1414, 0x8C));
        assert_eq!(DISPLAY_DESCRIPTION, "Microsoft Basic Display Driver");
        // The device ID is the hardware ID, the instance ID its upper-case
        // form under the root enumerator.
        assert_eq!(format!("{}\\0000", DEVICE_ID.to_ascii_uppercase()), INSTANCE_ID);
    }

    #[test]
    fn the_device_is_a_system_class_device_with_the_runners_properties() {
        let text = |which: u32| {
            let (_, data) = property(which).unwrap();
            let units: Vec<u16> = data.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16(&units).unwrap()
        };
        assert_eq!(text(0), "Microsoft Basic Display Driver\0");
        assert_eq!(text(1), "ROOT\\BasicDisplay\0\0");
        assert_eq!(text(4), "BasicDisplay\0");
        assert_eq!(text(7), "System\0");
        assert_eq!(text(8), format!("{SYSTEM_CLASS}\0"));
        assert_eq!(text(11), "(Standard display types)\0");
        assert_eq!(property(1).unwrap().0, 7, "REG_MULTI_SZ");
        assert_eq!(property(12), None, "no friendly name");
        assert_eq!(class_guid()[..8], [0x7d, 0xe9, 0x36, 0x4d, 0x25, 0xe3, 0xce, 0x11]);
        assert_eq!(class_guid()[8..], [0xbf, 0xc1, 0x08, 0x00, 0x2b, 0xe1, 0x03, 0x18]);
        let class = |name: &str| registry().iter().find(|(key, n, _)| *key == CLASS_KEY && *n == name).map(|(_, _, v)| *v);
        assert_eq!(class("DriverDesc"), Some("Microsoft Basic Display Driver"));
        assert_eq!(class("MatchingDeviceId"), Some(r"ROOT\BasicDisplay"));
        assert_eq!(class("ProviderName"), Some("Microsoft"));
        assert_eq!(class("InfPath"), Some("basicdisplay.inf"));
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
        assert!(lists_adapter(None, Some(DEVICE_ID), 0x2 | 0x8 | 0x4));
        assert!(lists_adapter(None, Some(&DEVICE_ID.to_ascii_uppercase()), 0x4));
        // The root enumerator; not the instance ID, which is no
        // enumerator (ERROR_INVALID_DATA on the runners, #2071).
        assert!(lists_adapter(None, Some("root"), 0x4));
        assert!(!lists_adapter(None, Some(INSTANCE_ID), 0x2 | 0x8 | 0x4));
        // Its class (System), and the display class, all of it.
        assert!(lists_adapter(Some(class_guid()), None, 0x2));
        assert!(lists_adapter(Some(guid_bytes(DISPLAY_CLASS)), None, 0x2));
        // Its second-GPU search (display device interfaces) finds none.
        assert!(!lists_adapter(Some(guid_bytes(DISPLAY_CLASS)), None, 0x2 | 0x10));
        // Another device, or another class.
        assert!(!lists_adapter(None, Some(r"USB\VID_1234&PID_5678"), 0x4));
        assert!(!lists_adapter(None, Some(r"PCI\VEN_1414&DEV_008C&SUBSYS_00000000&REV_00"), 0x4));
        assert!(!lists_adapter(None, None, 0x2));
        assert!(!lists_adapter(Some(guid_bytes("{36fc9e60-c465-11cf-8056-444553540000}")), None, 0x2));
    }
}
