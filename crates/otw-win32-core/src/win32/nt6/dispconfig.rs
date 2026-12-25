//! USER32's display configuration (GetDisplayConfigBufferSizes,
//! QueryDisplayConfig, DisplayConfigGetDeviceInfo, DisplayConfigSet-
//! DeviceInfo, SetDisplayConfig) and EnumDisplayDevices' adapters and
//! monitors (#2159, #2160), for 32- and 64-bit programs.
//!
//! Qt 6's `qwindows.dll` (OBS Studio, qBittorrent, VLC 4, KDE programs)
//! names a screen's monitor by QueryDisplayConfig's active paths: the
//! path whose source is the HMONITOR's GDI name (`\\.\DISPLAY1`, as
//! GetMonitorInfo gives it), its target's name (GET_TARGET_NAME), whose
//! `monitorDevicePath` it looks up among SETUPAPI's GUID_DEVINTERFACE_
//! MONITOR interfaces for the monitor's EDID (`monitor`, `devinfo`).
//! Chromium and Firefox ask the target's colour (GET_ADVANCED_COLOR_INFO,
//! GET_SDR_WHITE_LEVEL) the same way. Programs that walk a display's
//! monitors call EnumDisplayDevices with the display's name.
//!
//! What Windows answers, measured on GitHub's Windows Server 2022 and 2025
//! runners, 32- and 64-bit alike (scripts/windows-oracle/disp2159.c,
//! replayed by `dispconfig_tests` from `testdata/disp2159.txt`):
//!
//! - one active path, also for QDC_ALL_PATHS and QDC_DATABASE_CURRENT
//!   (whose topology is DISPLAYCONFIG_TOPOLOGY_INTERNAL, its target
//!   scaled "aspect ratio centred max" and its target mode's total size
//!   0); two modes, the target's first, then the source's. With
//!   QDC_VIRTUAL_MODE_AWARE the indexes are split (no clone group, no
//!   desktop image), and GetDisplayConfigBufferSizes asks room for a
//!   third mode the query does not fill. Exactly one of QDC_ALL_PATHS,
//!   QDC_ONLY_ACTIVE_PATHS and QDC_DATABASE_CURRENT, with only the
//!   virtual mode, HMD and virtual refresh flags beside it (GetDisplay-
//!   ConfigBufferSizes ignores the others, and for bad ones sets the path
//!   count to 0); a topology out exactly with
//!   the database; no room for a path ERROR_INVALID_PARAMETER, for the
//!   modes ERROR_INSUFFICIENT_BUFFER (the path count written);
//! - DisplayConfigGetDeviceInfo: each type's structure exactly its size
//!   (else ERROR_INVALID_PARAMETER; size 0 and a NULL packet
//!   ERROR_GEN_FAILURE); a source name for another adapter or id
//!   ERROR_GEN_FAILURE, a target's ERROR_INVALID_PARAMETER (the colour
//!   types' wrong id ERROR_GEN_FAILURE); the adapter's name for any id.
//!   The target's name: the EDID's monitor name, its manufacturer and
//!   product as the EDID's bytes read little-endian, flags
//!   friendlyNameFromEdid | edidIdsValid, the monitor interface's path in
//!   the registry's case; an SDR monitor's colour: no advanced colour
//!   (only the four flag bits written), RGB, 8 bits, white level 1000
//!   (80 nits); no virtual resolution (ERROR_NOT_SUPPORTED);
//! - DisplayConfigSetDeviceInfo: advanced colour and virtual resolution
//!   ERROR_NOT_SUPPORTED, target persistence and every other type
//!   ERROR_INVALID_PARAMETER;
//! - SetDisplayConfig: validating or applying the configuration in use,
//!   or the internal topology, succeeds without a change; clone, extend
//!   and external ERROR_GEN_FAILURE; another mode ERROR_BAD_CONFIGURATION;
//!   no or two of a topology, SDC_TOPOLOGY_SUPPLIED and
//!   SDC_USE_SUPPLIED_DISPLAY_CONFIG, neither SDC_VALIDATE nor SDC_APPLY,
//!   or missing arrays ERROR_INVALID_PARAMETER;
//! - EnumDisplayDevices(`\\.\DISPLAY1`, 0): `\\.\DISPLAY1\Monitor0`,
//!   "Generic PnP Monitor", ACTIVE | ATTACHED, `MONITOR\<PnP ID>\<its
//!   driver>` (with EDD_GET_DEVICE_INTERFACE_NAME the monitor interface's
//!   path in the registry's case), its driver key; index 1, another name
//!   or an empty one fails without a last error. The structure is written
//!   as far as its `cb` says, any `cb` (beyond the structure zeros).
//!
//! The runners' screen is Hyper-V's, whose driver gives placeholders for
//! its timings; OTW's target modes are the timing of its EDID (`monitor`):
//! the mode on the screen with reduced blanking at exactly 60 Hz. Its
//! output technology is the runners' (OTHER). One display: `displays`
//! lists it, and the rest of the module works over that list.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{adapter, gpu, monitor, ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_GEN_FAILURE: u64 = 31;
const ERROR_NOT_SUPPORTED: u64 = 50;
const ERROR_INVALID_PARAMETER: u64 = 87;
const ERROR_INSUFFICIENT_BUFFER: u64 = 122;
const ERROR_BAD_CONFIGURATION: u64 = 1610;

/// QDC_ALL_PATHS, QDC_ONLY_ACTIVE_PATHS, QDC_DATABASE_CURRENT.
const QDC_BASE: u32 = 0x7;
const QDC_DATABASE_CURRENT: u32 = 0x4;
const QDC_VIRTUAL_MODE_AWARE: u32 = 0x10;
/// What QueryDisplayConfig takes beside its base flag: the virtual mode,
/// HMD and virtual refresh rate flags.
const QDC_EXTRA: u32 = 0x10 | 0x20 | 0x40;

/// DISPLAYCONFIG_TOPOLOGY_INTERNAL.
const TOPOLOGY_INTERNAL: u32 = 1;

/// SetDisplayConfig's flags.
const SDC_TOPOLOGY: u32 = 0xF;
const SDC_TOPOLOGY_INTERNAL: u32 = 0x1;
const SDC_USE_DATABASE_CURRENT: u32 = 0xF;
const SDC_TOPOLOGY_SUPPLIED: u32 = 0x10;
const SDC_USE_SUPPLIED_DISPLAY_CONFIG: u32 = 0x20;
const SDC_VALIDATE: u32 = 0x40;
const SDC_APPLY: u32 = 0x80;

/// The structures' sizes (the same for 32- and 64-bit programs).
pub const PATH_INFO: u64 = 72;
pub const MODE_INFO: u64 = 64;
pub const DISPLAY_DEVICEW: usize = 840;
pub const DISPLAY_DEVICEA: usize = 424;

/// DISPLAYCONFIG_DEVICE_INFO_TYPE.
pub const GET_SOURCE_NAME: u32 = 1;
pub const GET_TARGET_NAME: u32 = 2;
pub const GET_TARGET_PREFERRED_MODE: u32 = 3;
pub const GET_ADAPTER_NAME: u32 = 4;
pub const SET_TARGET_PERSISTENCE: u32 = 5;
pub const GET_TARGET_BASE_TYPE: u32 = 6;
pub const GET_SUPPORT_VIRTUAL_RESOLUTION: u32 = 7;
pub const SET_SUPPORT_VIRTUAL_RESOLUTION: u32 = 8;
pub const GET_ADVANCED_COLOR_INFO: u32 = 9;
pub const SET_ADVANCED_COLOR_STATE: u32 = 10;
pub const GET_SDR_WHITE_LEVEL: u32 = 11;

/// DISPLAYCONFIG_OUTPUT_TECHNOLOGY_OTHER, as the runners' screen.
const TECHNOLOGY_OTHER: u32 = u32::MAX;
/// DISPLAYCONFIG_PIXELFORMAT_32BPP.
const PIXELFORMAT_32BPP: u32 = 4;
/// D3DKMDT_VSS_OTHER.
const VIDEO_STANDARD_OTHER: u32 = 255;
/// SDRWhiteLevel 1000: 80 nits, a plain monitor's.
const SDR_WHITE_LEVEL: u32 = 1000;

/// The target's id: the driver's to choose (the runners' Hyper-V screen
/// has one of its own); OTW's.
pub const TARGET_ID: u32 = 0x4F54;

/// A display: its source (GDI's name and id), its target (the monitor),
/// the mode on it and where it is on the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Display {
    pub name: &'static str,
    pub source: u32,
    pub target: u32,
    pub mode: adapter::Mode,
    pub position: (i32, i32),
}

/// OTW's displays: one, the screen in its physical mode (as
/// EnumDisplaySettings gives it, also to a DPI-unaware program).
pub fn displays(ctx: &ApiContext) -> Vec<Display> {
    let screen = crate::win32::virtualized::host_screen(&ctx.shared.borrow().gui);
    vec![Display { name: r"\\.\DISPLAY1", source: 0, target: TARGET_ID, mode: adapter::current(screen), position: (0, 0) }]
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DisplayConfigGetDeviceInfo" | "DisplayConfigSetDeviceInfo" => 1,
        "GetDisplayConfigBufferSizes" => 3,
        "EnumDisplayDevicesW" | "EnumDisplayDevicesA" => 4,
        "SetDisplayConfig" => 5,
        "QueryDisplayConfig" => 6,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    Some(match name {
        "GetDisplayConfigBufferSizes" => buffer_sizes(ctx, memory, a[0] as u32, a[1], a[2]),
        "QueryDisplayConfig" => query(ctx, memory, a[0] as u32, [a[1], a[2], a[3], a[4]], a[5]),
        "DisplayConfigGetDeviceInfo" => get_device_info(ctx, memory, a[0]),
        "DisplayConfigSetDeviceInfo" => set_device_info(ctx, memory, a[0]),
        "SetDisplayConfig" => set_config(ctx, memory, (a[0] as u32, a[1]), (a[2] as u32, a[3]), a[4] as u32),
        "EnumDisplayDevicesW" | "EnumDisplayDevicesA" => enum_display_devices(ctx, memory, name.ends_with('W'), a[0], a[1] as u32, a[2], a[3] as u32),
        _ => return None,
    })
}

/// Exactly one of the three base flags.
fn base_ok(flags: u32) -> bool {
    matches!(flags & QDC_BASE, 1 | 2 | 4)
}

/// (paths, modes) a query of `flags` fills: with QDC_VIRTUAL_MODE_AWARE
/// GetDisplayConfigBufferSizes asks room for a desktop image mode a path
/// does not have.
fn counts(ctx: &ApiContext, flags: u32, sizes: bool) -> (u32, u32) {
    let n = displays(ctx).len() as u32;
    let extra = u32::from(sizes && flags & QDC_VIRTUAL_MODE_AWARE != 0);
    (n, n * (2 + extra))
}

/// GetDisplayConfigBufferSizes(flags, &paths, &modes).
fn buffer_sizes(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, paths: u64, modes: u64) -> u64 {
    if paths == 0 || modes == 0 {
        return ERROR_INVALID_PARAMETER;
    }
    // (Bad flags: the path count 0, the mode count as it was.)
    if !base_ok(flags) {
        let _ = memory.write_u32_at(paths, 0);
        return ERROR_INVALID_PARAMETER;
    }
    let (np, nm) = counts(ctx, flags, true);
    let _ = memory.write_u32_at(paths, np);
    let _ = memory.write_u32_at(modes, nm);
    0
}

/// The timing of a mode, as OTW's EDID describes it: (pixel rate, total
/// width, total height), at exactly 60 Hz.
fn timing(mode: adapter::Mode) -> (u64, u32, u32) {
    let (h, v) = (mode.width + monitor::H_BLANK, mode.height + monitor::V_BLANK);
    (u64::from(h) * u64::from(v) * u64::from(adapter::REFRESH_HZ), h, v)
}

fn put(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// A DISPLAYCONFIG_VIDEO_SIGNAL_INFO (48 bytes) of `mode`; `total` false
/// leaves its total size 0 (the database's).
pub fn signal_info(mode: adapter::Mode, total: bool) -> [u8; 48] {
    let (rate, h, v) = timing(mode);
    let mut s = [0u8; 48];
    s[0..8].copy_from_slice(&rate.to_le_bytes());
    // hSyncFreq and vSyncFreq as rationals of the pixel rate (which
    // fits 32 bits for modes up to 8K).
    let rate32 = rate.min(u64::from(u32::MAX)) as u32;
    for (at, value) in [(8, rate32), (12, h), (16, rate32), (20, h * v), (24, mode.width), (28, mode.height)] {
        put(&mut s, at, value);
    }
    if total {
        put(&mut s, 32, h);
        put(&mut s, 36, v);
    }
    put(&mut s, 40, VIDEO_STANDARD_OTHER);
    // DISPLAYCONFIG_SCANLINE_ORDERING_PROGRESSIVE.
    put(&mut s, 44, 1);
    s
}

/// A LUID's two halves.
fn luid(bytes: &mut [u8], at: usize) {
    bytes[at..at + 8].copy_from_slice(&gpu::DISPLAY_LUID.to_le_bytes());
}

/// The DISPLAYCONFIG_PATH_INFO of display `index`, its modes at
/// 2 * index (the target's) and the next (the source's).
fn path_info(display: &Display, index: u32, flags: u32) -> [u8; 72] {
    let mut p = [0u8; 72];
    let (target_mode, source_mode) = (2 * index, 2 * index + 1);
    let aware = flags & QDC_VIRTUAL_MODE_AWARE != 0;
    let database = flags & QDC_BASE == QDC_DATABASE_CURRENT;
    luid(&mut p, 0);
    put(&mut p, 8, display.source);
    // (Virtual mode aware: no clone group, the source mode's index; no
    // desktop image, the target mode's index.)
    put(&mut p, 12, if aware { source_mode << 16 | 0xFFFF } else { source_mode });
    put(&mut p, 16, 1); // DISPLAYCONFIG_SOURCE_IN_USE
    luid(&mut p, 20);
    put(&mut p, 28, display.target);
    put(&mut p, 32, if aware { target_mode << 16 | 0xFFFF } else { target_mode });
    put(&mut p, 36, TECHNOLOGY_OTHER);
    put(&mut p, 40, 1); // DISPLAYCONFIG_ROTATION_IDENTITY
    // DISPLAYCONFIG_SCALING_IDENTITY; the database's
    // ASPECTRATIOCENTEREDMAX.
    put(&mut p, 44, if database { 4 } else { 1 });
    let (rate, h, v) = timing(display.mode);
    put(&mut p, 48, rate.min(u64::from(u32::MAX)) as u32);
    put(&mut p, 52, h * v);
    put(&mut p, 56, 1); // progressive
    put(&mut p, 60, 1); // targetAvailable
    put(&mut p, 64, 1); // DISPLAYCONFIG_TARGET_IN_USE
    put(&mut p, 68, 1); // DISPLAYCONFIG_PATH_ACTIVE
    p
}

/// A display's two DISPLAYCONFIG_MODE_INFOs: the target's, the source's.
fn mode_infos(display: &Display, flags: u32) -> [[u8; 64]; 2] {
    let database = flags & QDC_BASE == QDC_DATABASE_CURRENT;
    let mut target = [0u8; 64];
    put(&mut target, 0, 2); // DISPLAYCONFIG_MODE_INFO_TYPE_TARGET
    put(&mut target, 4, display.target);
    luid(&mut target, 8);
    target[16..64].copy_from_slice(&signal_info(display.mode, !database));
    let mut source = [0u8; 64];
    put(&mut source, 0, 1); // DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE
    put(&mut source, 4, display.source);
    luid(&mut source, 8);
    put(&mut source, 16, display.mode.width);
    put(&mut source, 20, display.mode.height);
    put(&mut source, 24, PIXELFORMAT_32BPP);
    put(&mut source, 28, display.position.0 as u32);
    put(&mut source, 32, display.position.1 as u32);
    [target, source]
}

/// QueryDisplayConfig(flags, &paths, paths, &modes, modes, topology).
fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, [path_count, paths, mode_count, modes]: [u64; 4], topology: u64) -> u64 {
    if !base_ok(flags) || flags & !(QDC_BASE | QDC_EXTRA) != 0 {
        return ERROR_INVALID_PARAMETER;
    }
    let database = flags & QDC_BASE == QDC_DATABASE_CURRENT;
    if database != (topology != 0) || path_count == 0 || mode_count == 0 {
        return ERROR_INVALID_PARAMETER;
    }
    let room = memory.read_u32_at(path_count).unwrap_or(0);
    if room == 0 || paths == 0 {
        return ERROR_INVALID_PARAMETER;
    }
    let all = displays(ctx);
    let (np, nm) = counts(ctx, flags, false);
    if room < np {
        return ERROR_INSUFFICIENT_BUFFER;
    }
    for (i, display) in all.iter().enumerate() {
        let _ = memory.write_bytes_at(paths + i as u64 * PATH_INFO, &path_info(display, i as u32, flags));
    }
    let _ = memory.write_u32_at(path_count, np);
    // (A NULL mode array is no room.)
    let room = memory.read_u32_at(mode_count).unwrap_or(0);
    if modes == 0 || room < nm {
        return ERROR_INSUFFICIENT_BUFFER;
    }
    for (i, display) in all.iter().enumerate() {
        for (j, info) in mode_infos(display, flags).iter().enumerate() {
            let _ = memory.write_bytes_at(modes + (2 * i + j) as u64 * MODE_INFO, info);
        }
    }
    let _ = memory.write_u32_at(mode_count, nm);
    if database {
        let _ = memory.write_u32_at(topology, TOPOLOGY_INTERNAL);
    }
    0
}

/// A packet's header: (type, size, adapter, id).
fn header(memory: &mut dyn GuestMemory, packet: u64) -> (u32, u32, u64, u32) {
    let read = |memory: &mut dyn GuestMemory, at: u64| memory.read_u32_at(packet + at).unwrap_or(0);
    let luid = u64::from(read(memory, 8)) | u64::from(read(memory, 12)) << 32;
    (read(memory, 0), read(memory, 4), luid, read(memory, 16))
}

/// The size of each DisplayConfigGetDeviceInfo type's structure.
fn get_size(kind: u32) -> Option<u32> {
    Some(match kind {
        GET_SOURCE_NAME => 84,
        GET_TARGET_NAME => 420,
        GET_TARGET_PREFERRED_MODE => 80,
        GET_ADAPTER_NAME => 276,
        GET_TARGET_BASE_TYPE | GET_SUPPORT_VIRTUAL_RESOLUTION | GET_SDR_WHITE_LEVEL => 24,
        GET_ADVANCED_COLOR_INFO => 32,
        _ => return None,
    })
}

/// UTF-16 of `text` in a field of `units` characters, zero-filled.
fn wide_field(text: &str, units: usize) -> Vec<u8> {
    let mut out: Vec<u8> = text.encode_utf16().take(units - 1).flat_map(u16::to_le_bytes).collect();
    out.resize(units * 2, 0);
    out
}

/// DisplayConfigGetDeviceInfo(packet).
fn get_device_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, packet: u64) -> u64 {
    if packet == 0 {
        return ERROR_GEN_FAILURE;
    }
    let (kind, size, adapter, id) = header(memory, packet);
    let Some(expected) = get_size(kind) else {
        return ERROR_INVALID_PARAMETER;
    };
    if size == 0 {
        return ERROR_GEN_FAILURE;
    }
    if size != expected {
        return ERROR_INVALID_PARAMETER;
    }
    let ours = adapter == gpu::DISPLAY_LUID;
    let all = displays(ctx);
    match kind {
        GET_SOURCE_NAME => {
            let Some(display) = all.iter().find(|d| ours && d.source == id) else {
                return ERROR_GEN_FAILURE;
            };
            let _ = memory.write_bytes_at(packet + 20, &wide_field(display.name, 32));
            0
        }
        GET_ADAPTER_NAME => {
            if !ours {
                return ERROR_INVALID_PARAMETER;
            }
            let _ = memory.write_bytes_at(packet + 20, &wide_field(crate::win32::devnode::LISTED_DISPLAY_INTERFACE_PATH, 128));
            0
        }
        _ => {
            if !ours {
                return ERROR_INVALID_PARAMETER;
            }
            let Some(display) = all.iter().find(|d| d.target == id) else {
                // (The colour types fail as the source name does.)
                return if matches!(kind, GET_ADVANCED_COLOR_INFO | GET_SDR_WHITE_LEVEL) { ERROR_GEN_FAILURE } else { ERROR_INVALID_PARAMETER };
            };
            target_info(memory, packet, kind, display)
        }
    }
}

/// The target types' answers for `display`'s monitor.
fn target_info(memory: &mut dyn GuestMemory, packet: u64, kind: u32, display: &Display) -> u64 {
    match kind {
        GET_TARGET_NAME => {
            let mut t = vec![0u8; 400];
            // friendlyNameFromEdid | edidIdsValid; the output technology;
            // the EDID's manufacturer and product, read little-endian.
            put(&mut t, 0, 0x5);
            put(&mut t, 4, TECHNOLOGY_OTHER);
            t[8..10].copy_from_slice(&monitor::MANUFACTURER_ID);
            t[10..12].copy_from_slice(&monitor::PRODUCT.to_le_bytes());
            t[16..144].copy_from_slice(&wide_field(monitor::NAME, 64));
            t[144..400].copy_from_slice(&wide_field(monitor::LISTED_INTERFACE_PATH, 128));
            let _ = memory.write_bytes_at(packet + 20, &t);
            0
        }
        GET_TARGET_PREFERRED_MODE => {
            // The EDID's preferred timing: the mode on the screen.
            let mut t = [0u8; 60];
            put(&mut t, 0, display.mode.width);
            put(&mut t, 4, display.mode.height);
            t[12..60].copy_from_slice(&signal_info(display.mode, true));
            let _ = memory.write_bytes_at(packet + 20, &t);
            0
        }
        GET_TARGET_BASE_TYPE => {
            let _ = memory.write_u32_at(packet + 20, TECHNOLOGY_OTHER);
            0
        }
        GET_ADVANCED_COLOR_INFO => {
            // No advanced colour: Windows writes the four flag bits
            // alone; RGB, 8 bits a channel.
            let value = memory.read_u32_at(packet + 20).unwrap_or(0) & !0xF;
            let _ = memory.write_u32_at(packet + 20, value);
            let _ = memory.write_u32_at(packet + 24, 0); // DISPLAYCONFIG_COLOR_ENCODING_RGB
            let _ = memory.write_u32_at(packet + 28, 8);
            0
        }
        GET_SDR_WHITE_LEVEL => {
            let _ = memory.write_u32_at(packet + 20, SDR_WHITE_LEVEL);
            0
        }
        // GET_SUPPORT_VIRTUAL_RESOLUTION
        _ => ERROR_NOT_SUPPORTED,
    }
}

/// DisplayConfigSetDeviceInfo(packet): nothing OTW's monitor can change.
fn set_device_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, packet: u64) -> u64 {
    if packet == 0 {
        return ERROR_GEN_FAILURE;
    }
    let (kind, size, adapter, id) = header(memory, packet);
    if !matches!(kind, SET_ADVANCED_COLOR_STATE | SET_SUPPORT_VIRTUAL_RESOLUTION) || size != 24 {
        // (SET_TARGET_PERSISTENCE too: the runners refused it.)
        return ERROR_INVALID_PARAMETER;
    }
    if adapter != gpu::DISPLAY_LUID || !displays(ctx).iter().any(|d| d.target == id) {
        return ERROR_INVALID_PARAMETER;
    }
    ERROR_NOT_SUPPORTED
}

/// SetDisplayConfig(paths, path array, modes, mode array, flags): what is
/// in use already, validated or applied without a change; nothing else.
fn set_config(ctx: &ApiContext, memory: &mut dyn GuestMemory, (path_count, paths): (u32, u64), (mode_count, modes): (u32, u64), flags: u32) -> u64 {
    let action = flags & (SDC_VALIDATE | SDC_APPLY);
    let topology = flags & SDC_TOPOLOGY;
    let supplied = flags & SDC_USE_SUPPLIED_DISPLAY_CONFIG != 0;
    let topology_supplied = flags & SDC_TOPOLOGY_SUPPLIED != 0;
    if action == 0 || action == SDC_VALIDATE | SDC_APPLY || u32::from(topology != 0) + u32::from(supplied) + u32::from(topology_supplied) != 1 {
        return ERROR_INVALID_PARAMETER;
    }
    if topology != 0 {
        if path_count != 0 || paths != 0 || mode_count != 0 || modes != 0 {
            return ERROR_INVALID_PARAMETER;
        }
        // One display: its topology is the internal one.
        return if matches!(topology, SDC_TOPOLOGY_INTERNAL | SDC_USE_DATABASE_CURRENT) { 0 } else { ERROR_GEN_FAILURE };
    }
    if path_count == 0 || paths == 0 {
        return ERROR_INVALID_PARAMETER;
    }
    if topology_supplied {
        if mode_count != 0 || modes != 0 {
            return ERROR_INVALID_PARAMETER;
        }
    } else if mode_count == 0 || modes == 0 {
        return ERROR_INVALID_PARAMETER;
    }
    if in_use(ctx, memory, (path_count, paths), (mode_count, modes)) {
        0
    } else {
        ERROR_BAD_CONFIGURATION
    }
}

/// Whether a configuration is the one in use: its active paths OTW's,
/// its source and target modes the modes on them.
fn in_use(ctx: &ApiContext, memory: &mut dyn GuestMemory, (path_count, paths): (u32, u64), (mode_count, modes): (u32, u64)) -> bool {
    let all = displays(ctx);
    let u32_at = |memory: &mut dyn GuestMemory, at: u64| memory.read_u32_at(at).unwrap_or(0);
    let luid_at = |memory: &mut dyn GuestMemory, at: u64| u64::from(u32_at(memory, at)) | u64::from(u32_at(memory, at + 4)) << 32;
    let mut active = 0;
    for i in 0..u64::from(path_count.min(64)) {
        let at = paths + i * PATH_INFO;
        if u32_at(memory, at + 68) & 1 == 0 {
            continue;
        }
        let (source, target) = (u32_at(memory, at + 8), u32_at(memory, at + 28));
        if luid_at(memory, at) != gpu::DISPLAY_LUID || luid_at(memory, at + 20) != gpu::DISPLAY_LUID || !all.iter().any(|d| d.source == source && d.target == target) {
            return false;
        }
        active += 1;
    }
    if active == 0 {
        return false;
    }
    for i in 0..u64::from(mode_count.min(128)) {
        let at = modes + i * MODE_INFO;
        let (kind, id) = (u32_at(memory, at), u32_at(memory, at + 4));
        if luid_at(memory, at + 8) != gpu::DISPLAY_LUID {
            return false;
        }
        let size = (u32_at(memory, at + 16), u32_at(memory, at + 20));
        let fits = match kind {
            1 => all.iter().any(|d| d.source == id && size == (d.mode.width, d.mode.height) && (u32_at(memory, at + 28), u32_at(memory, at + 32)) == (d.position.0 as u32, d.position.1 as u32)),
            2 => all.iter().any(|d| d.target == id && (u32_at(memory, at + 40), u32_at(memory, at + 44)) == (d.mode.width, d.mode.height)),
            // A desktop image.
            3 => true,
            _ => false,
        };
        if !fits {
            return false;
        }
    }
    true
}

/// A DISPLAY_DEVICE (W: 840 bytes, A: 424) of the given strings.
fn display_device(wide: bool, cb: u32, [name, string, id, key]: [&str; 4], state: u32) -> Vec<u8> {
    let (units, len) = if wide { (2, DISPLAY_DEVICEW) } else { (1, DISPLAY_DEVICEA) };
    let mut bytes = vec![0u8; len];
    put(&mut bytes, 0, cb);
    let mut field = |at: usize, chars: usize, text: &str| {
        let data: Vec<u8> = if wide { wide_field(text, chars) } else {
            let mut ansi: Vec<u8> = text.bytes().take(chars - 1).collect();
            ansi.resize(chars, 0);
            ansi
        };
        bytes[at..at + chars * units].copy_from_slice(&data);
    };
    field(4, 32, name);
    field(4 + 32 * units, 128, string);
    let flags_at = 4 + 160 * units;
    field(flags_at + 4, 128, id);
    field(flags_at + 4 + 128 * units, 128, key);
    put(&mut bytes, flags_at, state);
    bytes
}

/// EnumDisplayDevices(device, index, &DISPLAY_DEVICE, flags): with no
/// device the display adapters, with a display's name its monitor.
#[allow(clippy::too_many_arguments)]
pub fn enum_display_devices(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, device: u64, index: u32, out: u64, flags: u32) -> u64 {
    // (Windows faults on a NULL structure.)
    if out == 0 {
        return 0;
    }
    let all = displays(ctx);
    let class_key = |driver: &str| format!(r"\Registry\Machine\System\CurrentControlSet\Control\Class\{driver}");
    let cb = memory.read_u32_at(out).unwrap_or(0);
    let len = if wide { DISPLAY_DEVICEW } else { DISPLAY_DEVICEA };
    // As far as `cb` says (beyond the structure zeros, up to a page);
    // a failure leaves it zeros, without a last error.
    let end = (cb as usize).min(len + 4096);
    let write = |memory: &mut dyn GuestMemory, mut bytes: Vec<u8>| {
        bytes.resize(end.max(4), 0);
        if end > 4 {
            let _ = memory.write_bytes_at(out + 4, &bytes[4..end]);
        }
    };
    let none = |memory: &mut dyn GuestMemory| {
        write(memory, Vec::new());
        0
    };
    let (strings, state): ([String; 4], u32) = if device == 0 {
        let Some(display) = all.get(index as usize) else {
            return none(memory);
        };
        // The Basic Display Driver (`gpu`): its description, hardware ID
        // and video key; ATTACHED_TO_DESKTOP | PRIMARY_DEVICE.
        ([display.name.into(), gpu::DISPLAY_DESCRIPTION.into(), gpu::DEVICE_ID.into(), gpu::DEVICE_KEY.into()], 0x5)
    } else {
        let name = if wide {
            String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, device))
        } else {
            crate::win32::unicode::ansi_to_string(&crate::win32::read_cstr_at(memory, device))
        };
        let Some(display) = all.iter().find(|d| d.name.eq_ignore_ascii_case(&name)) else {
            return none(memory);
        };
        if index != 0 {
            return none(memory);
        }
        // EDD_GET_DEVICE_INTERFACE_NAME: the monitor interface's path.
        let id = if flags & 1 != 0 { monitor::LISTED_INTERFACE_PATH.to_string() } else { format!(r"{}\{}", monitor::HARDWARE_ID, monitor::DRIVER) };
        // DISPLAY_DEVICE_ACTIVE | DISPLAY_DEVICE_ATTACHED.
        ([format!(r"{}\Monitor0", display.name), monitor::DESCRIPTION.into(), id, class_key(monitor::DRIVER)], 0x3)
    };
    let [name, string, id, key] = &strings;
    write(memory, display_device(wide, cb, [name, string, id, key], state));
    1
}

#[cfg(test)]
#[path = "dispconfig_tests.rs"]
mod tests;
