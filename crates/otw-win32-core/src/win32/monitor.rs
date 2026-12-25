//! OTW's monitor as Windows' device manager describes it (#2118): the
//! one monitor of OTW's one display, a child of the display device
//! (`gpu`), with the monitor interface Qt 6 finds it by and an EDID block
//! of OTW's own in its hardware key.
//!
//! What Windows has, measured on GitHub's Windows Server 2022 and 2025
//! runners (scripts/windows-oracle/dev2118.c, replayed by
//! `devinfo_open_tests` from `testdata/dev2118-x86.txt` and `-x64.txt`):
//! one Monitor-class device per display, `DISPLAY\<PnP ID>\<n>&<hash>&<n>&
//! UID<n>` (the PnP ID is the EDID's manufacturer and product code), with
//! hardware ID `MONITOR\<PnP ID>`, compatible ID `*PNP09FF`, the inbox
//! driver "Generic PnP Monitor" (service `monitor`, manufacturer
//! "(Standard monitor types)", driver key `{4d36e96e-...}\0000`), one
//! active `GUID_DEVINTERFACE_MONITOR` interface whose path follows the
//! display adapter's rule (`\\?\`, the instance ID in lower case with `#`
//! for `\`, `#` and the interface class), and status 0x0180600A. Its
//! hardware key, `Enum\<instance ID>\Device Parameters`, holds `EDID`, a
//! REG_BINARY of 128 bytes (EDID 1.4, digital, no extension blocks).
//!
//! The runners' monitor is their Hyper-V screen's, a child of its
//! adapter; OTW's screen is the Basic Display Driver's, so OTW's monitor
//! is that device's child. Its EDID is not a real monitor's: OTW makes
//! one (`edid`) with its own manufacturer ID, `OTW`, and the display's
//! mode as its size and preferred timing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The monitor's instance ID as `CM_Get_Device_ID` gives it (upper case).
pub const INSTANCE_ID: &str = r"DISPLAY\OTW0001\1&4F545700&0&UID0";
/// As the lists and the registry spell it.
pub const LISTED_ID: &str = r"DISPLAY\OTW0001\1&4f545700&0&UID0";
/// Its enumerator and device (`DISPLAY\<PnP ID>`).
pub const ENUMERATOR: &str = "DISPLAY";
pub const ENUMERATOR_DEVICE: &str = r"DISPLAY\OTW0001";
/// `SPDRP_HARDWAREID` and `SPDRP_COMPATIBLEIDS`.
pub const HARDWARE_ID: &str = r"MONITOR\OTW0001";
pub const COMPATIBLE_ID: &str = "*PNP09FF";
/// The monitor class.
pub const CLASS: &str = "{4d36e96e-e325-11ce-bfc1-08002be10318}";
/// GUID_DEVINTERFACE_MONITOR.
pub const INTERFACE: &str = "{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
/// The interface's path as SETUPAPI gives it (lower case).
pub const INTERFACE_PATH: &str = r"\\?\display#otw0001#1&4f545700&0&uid0#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
/// As `CM_Get_Device_Interface_List` spells it (the registry's case).
pub const LISTED_INTERFACE_PATH: &str = r"\\?\DISPLAY#OTW0001#1&4f545700&0&UID0#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
/// `SPDRP_DRIVER`, and the driver's key.
pub const DRIVER: &str = r"{4d36e96e-e325-11ce-bfc1-08002be10318}\0000";
pub const CLASS_KEY: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Class\{4d36e96e-e325-11ce-bfc1-08002be10318}\0000";
/// The inbox driver's description, manufacturer and service.
pub const DESCRIPTION: &str = "Generic PnP Monitor";
pub const MANUFACTURER: &str = "(Standard monitor types)";
pub const SERVICE: &str = "monitor";
/// `CM_Get_DevNode_Status`'s status, as the runners'.
pub const STATUS: u32 = 0x0180_600A;

/// EDID's manufacturer ID for `OTW`: three letters of five bits each (A
/// is 1), big-endian.
pub const MANUFACTURER_ID: [u8; 2] = {
    let id: u16 = ((b'O' - b'@') as u16) << 10 | ((b'T' - b'@') as u16) << 5 | (b'W' - b'@') as u16;
    id.to_be_bytes()
};
/// The product code, little-endian in the EDID (`OTW` and it in hex are
/// the PnP ID, `OTW0001`).
pub const PRODUCT: u16 = 0x0001;
/// The monitor's name in its EDID.
pub const NAME: &str = "OTW Display";

/// The monitor's driver key's values, as the runners' inbox driver keeps
/// them (`monitor.inf`): (key, name, value).
pub fn registry() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        (CLASS_KEY, "DriverDesc", DESCRIPTION),
        (CLASS_KEY, "ProviderName", "Microsoft"),
        (CLASS_KEY, "DriverDate", crate::win32::gpu::DRIVER_DATE),
        (CLASS_KEY, "DriverVersion", crate::win32::gpu::DRIVER_VERSION),
        (CLASS_KEY, "InfPath", "monitor.inf"),
        (CLASS_KEY, "InfSection", "PnPMonitor.Install"),
        (CLASS_KEY, "MatchingDeviceId", COMPATIBLE_ID),
        (CLASS_KEY, "MaxResolution", "1600,1200"),
        (CLASS_KEY, "DPMS", "1"),
    ]
}

/// `SetupDiGetDeviceRegistryPropertyW`'s value for a property of the
/// monitor: (registry type, UTF-16 data with its terminators). The 2025
/// runner had a friendly name, the 2022 one none: OTW's has none.
pub fn property(property: u32) -> Option<(u32, Vec<u8>)> {
    const REG_SZ: u32 = 1;
    const REG_MULTI_SZ: u32 = 7;
    let wide = |text: &str, extra: usize| -> Vec<u8> {
        text.encode_utf16().chain(std::iter::repeat_n(0, 1 + extra)).flat_map(u16::to_le_bytes).collect()
    };
    match property {
        // SPDRP_DEVICEDESC
        0 => Some((REG_SZ, wide(DESCRIPTION, 0))),
        // SPDRP_HARDWAREID, SPDRP_COMPATIBLEIDS
        1 => Some((REG_MULTI_SZ, wide(HARDWARE_ID, 1))),
        2 => Some((REG_MULTI_SZ, wide(COMPATIBLE_ID, 1))),
        // SPDRP_SERVICE
        4 => Some((REG_SZ, wide(SERVICE, 0))),
        // SPDRP_CLASS, SPDRP_CLASSGUID
        7 => Some((REG_SZ, wide("Monitor", 0))),
        8 => Some((REG_SZ, wide(CLASS, 0))),
        // SPDRP_DRIVER
        9 => Some((REG_SZ, wide(DRIVER, 0))),
        // SPDRP_MFG
        11 => Some((REG_SZ, wide(MANUFACTURER, 0))),
        // SPDRP_ENUMERATOR_NAME
        0x16 => Some((REG_SZ, wide(ENUMERATOR, 0))),
        _ => None,
    }
}

/// The display's size in millimetres for `pixels` (as GetDeviceCaps'
/// HORZSIZE and VERTSIZE, at 96 DPI).
fn millimetres(pixels: u32) -> u32 {
    crate::win32::gdi::screen_mm(pixels.min(i32::MAX as u32 / 254) as i32).max(1) as u32
}

/// An EDID 1.4 base block of OTW's own for a display of `width` x
/// `height` pixels: the header, OTW's manufacturer ID and product code,
/// a digital input, the size in centimetres, sRGB colours, the mode as
/// the preferred detailed timing (60 Hz, reduced blanking), the name, and
/// a checksum that makes its 128 bytes sum to 0.
pub fn edid(width: u32, height: u32) -> [u8; 128] {
    let mut e = [0u8; 128];
    e[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
    e[8..10].copy_from_slice(&MANUFACTURER_ID);
    e[10..12].copy_from_slice(&PRODUCT.to_le_bytes());
    // Serial number 0, week unknown, made in 2026; EDID 1.4.
    e[17] = (2026 - 1990) as u8;
    e[18] = 1;
    e[19] = 4;
    // Digital input; the size in centimetres; gamma 2.2; sRGB, the
    // preferred timing is the native mode, RGB 4:4:4.
    e[20] = 0x80;
    let (mm_w, mm_h) = (millimetres(width), millimetres(height));
    e[21] = (mm_w.div_ceil(10)).min(255) as u8;
    e[22] = (mm_h.div_ceil(10)).min(255) as u8;
    e[23] = 120;
    e[24] = 0x06;
    e[25..35].copy_from_slice(&chromaticity());
    // No established timings; the eight standard timings unused.
    for slot in e[38..54].chunks_mut(2) {
        slot.copy_from_slice(&[0x01, 0x01]);
    }
    e[54..72].copy_from_slice(&detailed_timing(width, height, mm_w, mm_h));
    // The name (a display descriptor, tag 0xFC): up to 13 bytes, a line
    // feed after it and spaces to the end.
    let mut name = [0u8; 18];
    name[3] = 0xFC;
    let text = &mut name[5..];
    text.fill(b' ');
    text[..NAME.len()].copy_from_slice(NAME.as_bytes());
    text[NAME.len()] = b'\n';
    e[72..90].copy_from_slice(&name);
    // Two dummy descriptors (tag 0x10).
    e[93] = 0x10;
    e[111] = 0x10;
    // No extension blocks; the checksum.
    let sum = e[..127].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    e[127] = sum.wrapping_neg();
    e
}

/// The sRGB primaries and white point (IEC 61966-2-1: red 0.640, 0.330;
/// green 0.300, 0.600; blue 0.150, 0.060; D65 0.3127, 0.3290) as EDID
/// keeps them: ten bits each, the low two bits in the first two bytes.
fn chromaticity() -> [u8; 10] {
    // (Each in ten-thousandths, rounded to 1/1024.)
    let ten = |value: u32| (value * 1024 + 5000) / 10000;
    let [rx, ry, gx, gy, bx, by, wx, wy] = [6400, 3300, 3000, 6000, 1500, 600, 3127, 3290].map(ten);
    let low = |a: u32, b: u32, c: u32, d: u32| ((a & 3) << 6 | (b & 3) << 4 | (c & 3) << 2 | (d & 3)) as u8;
    [
        low(rx, ry, gx, gy),
        low(bx, by, wx, wy),
        (rx >> 2) as u8,
        (ry >> 2) as u8,
        (gx >> 2) as u8,
        (gy >> 2) as u8,
        (bx >> 2) as u8,
        (by >> 2) as u8,
        (wx >> 2) as u8,
        (wy >> 2) as u8,
    ]
}

/// The blanking of OTW's timings (reduced blanking): pixels across and
/// lines down beyond the visible ones. The display configuration's
/// target modes (`nt6::dispconfig`) total the same.
pub const H_BLANK: u32 = 160;
pub const V_BLANK: u32 = 30;

/// A detailed timing descriptor for the mode at 60 Hz with reduced
/// blanking (160 pixels across: 48 front porch, 32 sync; 30 lines down: 3
/// front porch, 6 sync), its size in millimetres, digital separate sync.
/// The fields hold 12 bits of pixels and a 16-bit clock in 10 kHz: larger
/// modes are cut to them.
fn detailed_timing(width: u32, height: u32, mm_w: u32, mm_h: u32) -> [u8; 18] {
    let (h, v) = (width.clamp(1, 4095), height.clamp(1, 4095));
    let (h_blank, h_front, h_sync) = (H_BLANK, 48u32, 32u32);
    let (v_blank, v_front, v_sync) = (V_BLANK, 3u32, 6u32);
    let clock = ((u64::from(h + h_blank) * u64::from(v + v_blank) * 60) / 10_000).clamp(1, 0xFFFF) as u16;
    let (mm_w, mm_h) = (mm_w.min(4095), mm_h.min(4095));
    let mut d = [0u8; 18];
    d[0..2].copy_from_slice(&clock.to_le_bytes());
    d[2] = h as u8;
    d[3] = h_blank as u8;
    d[4] = ((h >> 8) << 4 | (h_blank >> 8)) as u8;
    d[5] = v as u8;
    d[6] = v_blank as u8;
    d[7] = ((v >> 8) << 4 | (v_blank >> 8)) as u8;
    d[8] = h_front as u8;
    d[9] = h_sync as u8;
    d[10] = ((v_front & 0xF) << 4 | (v_sync & 0xF)) as u8;
    d[11] = ((h_front >> 8) << 6 | (h_sync >> 8) << 4 | (v_front >> 4) << 2 | (v_sync >> 4)) as u8;
    d[12] = mm_w as u8;
    d[13] = mm_h as u8;
    d[14] = ((mm_w >> 8) << 4 | (mm_h >> 8)) as u8;
    d[17] = 0x1E;
    d
}

/// The display's EDID now: the mode on the screen.
pub fn current_edid(ctx: &crate::win32::ApiContext) -> [u8; 128] {
    let screen = crate::win32::virtualized::host_screen(&ctx.shared.borrow().gui);
    let mode = crate::win32::adapter::current(screen);
    edid(mode.width, mode.height)
}
