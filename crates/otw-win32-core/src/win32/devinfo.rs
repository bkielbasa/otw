//! SETUPAPI's device information sets (#192, #1799, #2071, #2118).
//!
//! A set (`HDEVINFO`) is an object of the process: a list of devices,
//! made by `SetupDiGetClassDevs` (the devices of a class, of an
//! enumerator, of all classes, or those with interfaces of a class) or
//! `SetupDiCreateDeviceInfoList` (empty, maybe tied to a class), walked
//! by `SetupDiEnumDeviceInfo` and `SetupDiEnumDeviceInterfaces` and
//! freed by `SetupDiDestroyDeviceInfoList`.
//!
//! OTW's devices (`devnode`) are the display device (`gpu`): the Basic
//! Display Driver, the System-class root device `ROOT\BASICDISPLAY\0000`,
//! with one interface, a display adapter's; its monitor (`monitor`), a
//! Monitor-class device with one monitor interface; and the root, which
//! only `SetupDiOpenDeviceInfo` puts in a set. A set for any other class
//! is empty, as a Windows machine's is for a class it has no devices of
//! (#2071: OBS Studio looks for capture cards' interfaces at start).
//!
//! What Windows answers, measured on GitHub's Windows Server 2022 and
//! 2025 runners, 32- and 64-bit (scripts/windows-oracle/dev2071.c,
//! replayed by `devinfo_tests` from `testdata/dev2071-x86.txt` and
//! `-x64.txt`; dev2118.c, by `devinfo_open_tests` from `dev2118-*.txt`):
//!
//! - `SetupDiGetClassDevs` gives a set, with the last error 0, for any
//!   class: none of its devices there is an empty set, not a failure.
//!   A NULL class without `DIGCF_ALLCLASSES` is ERROR_INVALID_PARAMETER;
//!   `DIGCF_DEFAULT` ERROR_INVALID_FLAGS, with `DIGCF_DEVICEINTERFACE`
//!   ERROR_NO_DEFAULT_DEVICE_INTERFACE; with `DIGCF_DEVICEINTERFACE` the
//!   enumerator is an instance ID, and one of no device is
//!   ERROR_INVALID_DATA; without it the enumerator is an enumerator
//!   (`ROOT`, `DISPLAY`) or an enumerator and a device
//!   (`ROOT\BasicDisplay`): an instance ID there, or an empty one, is
//!   ERROR_INVALID_DATA and a name nothing has an empty set. All failures
//!   give INVALID_HANDLE_VALUE. Unknown flag bits are ignored. A set made
//!   for one class (no `DIGCF_ALLCLASSES`, no `DIGCF_DEVICEINTERFACE`)
//!   has that class;
//! - on an empty set both enumerations fail with ERROR_NO_MORE_ITEMS
//!   whatever their structure (its size, NULL, a NULL interface class);
//!   on one with devices a NULL structure or class is
//!   ERROR_INVALID_PARAMETER and a `cbSize` other than the structure's
//!   (28 for a 32-bit program, 32 for a 64-bit one, both) is
//!   ERROR_INVALID_USER_BUFFER; past the end, or an interface class the
//!   devices lack, ERROR_NO_MORE_ITEMS. An interface is active
//!   (`SPINT_ACTIVE`);
//! - a NULL set, INVALID_HANDLE_VALUE or memory that is no set is
//!   ERROR_INVALID_HANDLE for every function;
//! - a device is named by its `SP_DEVINFO_DATA`'s Reserved field, not
//!   its DevInst, an interface by its `SP_DEVICE_INTERFACE_DATA`'s: one
//!   of no device of the set, or a `cbSize` that is wrong, is
//!   ERROR_INVALID_PARAMETER for `SetupDiGetDeviceRegistryProperty`;
//! - `SetupDiGetDeviceRegistryProperty`: a property past the last is
//!   ERROR_INVALID_REG_PROPERTY, one the device lacks ERROR_INVALID_DATA
//!   (the root lacks them all), a NULL buffer with a size
//!   ERROR_INVALID_USER_BUFFER, too small a buffer
//!   ERROR_INSUFFICIENT_BUFFER with the type and the size needed given
//!   (the A function's size is half the W one's);
//! - `SetupDiGetDeviceInterfaceDetail`'s two calls: with no buffer
//!   (and a size of 0) ERROR_INSUFFICIENT_BUFFER and the size needed,
//!   `offsetof(DevicePath)` (4) and the path with its terminator; a NULL
//!   buffer with a size ERROR_INVALID_USER_BUFFER; a buffer whose
//!   `cbSize` is not the structure's (A: 5 and W: 6 for a 32-bit program,
//!   8 for a 64-bit one) ERROR_INVALID_USER_BUFFER; too small a buffer
//!   ERROR_INSUFFICIENT_BUFFER. The device's SP_DEVINFO_DATA is filled
//!   in on both calls (a wrong `cbSize` there: ERROR_INVALID_USER_BUFFER).
//!   The path is `\\?\` and the instance ID in lower case with `#` for
//!   `\`, `#` and the interface class;
//! - `SetupDiGetDeviceInstanceId` needs the ID's characters and its
//!   terminator (ERROR_INSUFFICIENT_BUFFER, the count given);
//! - `SetupDiGetDeviceInfoListClass` of a set without a class is
//!   ERROR_NO_ASSOCIATED_CLASS;
//! - `SetupDiOpenDeviceInterface` puts an interface's device in a set
//!   by the interface's path (either spelling, SETUPAPI's or CFGMGR32's);
//!   a path of no interface is ERROR_NO_SUCH_DEVICE_INTERFACE. With
//!   `DIODI_NO_ADD` (Qt 6's, on the set it enumerated) it gives one the
//!   set has and is ERROR_NO_SUCH_DEVICE_INTERFACE for one it lacks;
//!   another flag is ERROR_INVALID_FLAGS. `SetupDiOpenDeviceInfo` puts a
//!   device in by its instance ID (any case; an empty or NULL one is the
//!   root, of no class, GUID_NULL): one of no device is
//!   ERROR_NO_SUCH_DEVINST, text that is no ID ERROR_INVALID_DEVINST_NAME,
//!   a set of another class ERROR_CLASS_MISMATCH. Opening one the set has
//!   gives it again. `SetupDiDeleteDeviceInfo` takes a device out (a
//!   second time: ERROR_INVALID_PARAMETER); wrong `cbSize`s are
//!   ERROR_INVALID_USER_BUFFER;
//! - `SetupDiOpenDevRegKey(set, device, scope, profile, key type,
//!   access)` opens a device's key (`devnode`): `DIREG_DEV` its hardware
//!   key, `DIREG_DRV` its driver key, for `DICS_FLAG_GLOBAL` whatever the
//!   profile. A key type or scope other than those (`DIREG_BOTH`, 0, 8)
//!   is ERROR_INVALID_FLAGS; `DICS_FLAG_CONFIGSPECIFIC`, and a key that is
//!   not there (the root's), ERROR_KEY_DOES_NOT_EXIST; no access asked
//!   ERROR_ACCESS_DENIED; a NULL device, a wrong `cbSize` or another
//!   set's device ERROR_INVALID_PARAMETER. Every failure gives
//!   INVALID_HANDLE_VALUE;
//! - every success, `SetupDiDestroyDeviceInfoList`'s too, sets the last
//!   error to 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::devnode::{Device, Key};
use crate::win32::{gpu, monitor, unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// The first set's handle (an opaque value; Windows' are heap
/// addresses).
pub const FIRST_SET: u32 = 0xD15A_0001;

const DIGCF_DEFAULT: u32 = 0x1;
const DIGCF_ALLCLASSES: u32 = 0x4;
const DIGCF_DEVICEINTERFACE: u32 = 0x10;
const SPINT_ACTIVE: u32 = 1;
const DIODI_NO_ADD: u64 = 1;
const DICS_FLAG_GLOBAL: u64 = 1;
const DICS_FLAG_CONFIGSPECIFIC: u64 = 2;
const DIREG_DEV: u64 = 1;
const DIREG_DRV: u64 = 2;

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_DATA: u32 = 13;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_NO_MORE_ITEMS: u32 = 259;
const ERROR_INVALID_FLAGS: u32 = 1004;
const ERROR_INVALID_USER_BUFFER: u32 = 1784;
/// SETUPAPI's own errors (APPLICATION_ERROR_MASK | ERROR_SEVERITY_ERROR).
const ERROR_NO_ASSOCIATED_CLASS: u32 = 0xE000_0200;
const ERROR_KEY_DOES_NOT_EXIST: u32 = 0xE000_0204;
const ERROR_INVALID_REG_PROPERTY: u32 = 0xE000_0209;
const ERROR_NO_DEFAULT_DEVICE_INTERFACE: u32 = 0xE000_021A;
const ERROR_CLASS_MISMATCH: u32 = 0xE000_0201;
const ERROR_INVALID_DEVINST_NAME: u32 = 0xE000_0205;
const ERROR_NO_SUCH_DEVINST: u32 = 0xE000_020B;
const ERROR_NO_SUCH_DEVICE_INTERFACE: u32 = 0xE000_0225;
/// SPDRP_MAXIMUM_PROPERTY: the first property number there is not.
const SPDRP_MAXIMUM_PROPERTY: u32 = 0x25;
/// What marks an interface's Reserved value from its device's.
const INTERFACE_TOKEN: u32 = 0x8000_0000;
/// INVALID_HANDLE_VALUE, as a handle is returned.
const INVALID_HANDLE: u64 = u64::MAX;

/// One device information set: its class and its devices, each by the
/// Reserved value its SP_DEVINFO_DATA carries.
#[derive(Debug, Default)]
struct Set {
    class: Option<[u8; 16]>,
    devices: Vec<(u32, Device)>,
}

/// A process's sets.
#[derive(Debug, Default)]
pub struct Sets {
    next: u32,
    next_token: u32,
    sets: BTreeMap<u32, Set>,
}

impl Sets {
    fn make(&mut self, class: Option<[u8; 16]>) -> u32 {
        let handle = FIRST_SET + self.next * 0x10;
        self.next += 1;
        self.sets.insert(handle, Set { class, devices: Vec::new() });
        handle
    }

    fn add(&mut self, handle: u32, device: Device) -> u32 {
        self.next_token += 1;
        let token = 0x00DE_0000 + self.next_token;
        if let Some(set) = self.sets.get_mut(&handle) {
            set.devices.push((token, device));
        }
        token
    }

    /// The device in a set, if it is there.
    fn find(&self, handle: u32, device: Device) -> Option<u32> {
        self.sets.get(&handle)?.devices.iter().find(|(_, d)| *d == device).map(|(token, _)| *token)
    }

    /// A device in a set, added if it is not there (opening a device a set
    /// has gives the one it has).
    fn open(&mut self, handle: u32, device: Device) -> u32 {
        match self.find(handle, device) {
            Some(token) => token,
            None => self.add(handle, device),
        }
    }
}

/// The set a handle names: only low 32-bit values are handed out, so a
/// 64-bit value with a high half names none.
fn set_handle(value: u64) -> Option<u32> {
    u32::try_from(value).ok()
}

fn with_sets<R>(ctx: &ApiContext, f: impl FnOnce(&mut Sets) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    let _ = shared.ext.get::<Sets>();
    f(shared.ext.find_mut::<Sets>().expect("made above"))
}

/// The size of SP_DEVINFO_DATA and SP_DEVICE_INTERFACE_DATA (a GUID
/// between a DWORD and a DWORD and a ULONG_PTR): 28 or 32.
pub fn data_size(ptr_size: u32) -> u32 {
    if ptr_size == 8 { 32 } else { 28 }
}

/// SP_DEVICE_INTERFACE_DETAIL_DATA's `cbSize`: a DWORD and the first
/// character, padded to a pointer's alignment in a 64-bit program.
pub fn detail_size(ptr_size: u32, wide: bool) -> u32 {
    match (ptr_size, wide) {
        (8, _) => 8,
        (_, true) => 6,
        (_, false) => 5,
    }
}

/// The bytes `SetupDiGetDeviceInterfaceDetail` needs for `path`: the
/// DWORD before it, then the path and its terminator.
pub fn detail_needed(path: &str, wide: bool) -> u32 {
    let units = path.encode_utf16().count() as u32 + 1;
    4 + if wide { 2 * units } else { units }
}

/// Whether `SetupDiGetClassDevs` lists the monitor (not its interfaces):
/// of its class or all classes, of no enumerator, `DISPLAY` or its
/// enumerator and device.
fn lists_monitor(class: Option<[u8; 16]>, enumerator: Option<&str>, flags: u32) -> bool {
    let of_class = class == Some(gpu::guid_bytes(monitor::CLASS)) || flags & DIGCF_ALLCLASSES != 0;
    of_class
        && enumerator.is_none_or(|name| [monitor::ENUMERATOR, monitor::ENUMERATOR_DEVICE].iter().any(|known| name.eq_ignore_ascii_case(known)))
}

/// The devices `SetupDiGetClassDevs` lists, or the error it fails with.
/// `enumerator`: the text given, if any.
pub fn class_devs(class: Option<[u8; 16]>, enumerator: Option<&str>, flags: u32) -> Result<Vec<Device>, u32> {
    let interfaces = flags & DIGCF_DEVICEINTERFACE != 0;
    if class.is_none() && flags & DIGCF_ALLCLASSES == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if flags & DIGCF_DEFAULT != 0 {
        // The default interface of a class: none is set on OTW's (nor on
        // the runners' for display adapters).
        return Err(if interfaces { ERROR_NO_DEFAULT_DEVICE_INTERFACE } else { ERROR_INVALID_FLAGS });
    }
    if interfaces {
        // The enumerator is the instance ID of the device whose interfaces
        // are wanted.
        let of: Vec<Device> = match enumerator {
            None => Device::ALL.to_vec(),
            Some(id) => vec![Device::of_id(id).ok_or(ERROR_INVALID_DATA)?],
        };
        let all = flags & DIGCF_ALLCLASSES != 0;
        return Ok(of.into_iter().filter(|d| d.interface().is_some() && (all || class.is_some_and(|c| d.has_interface(c)))).collect());
    }
    if enumerator.is_some_and(|name| name.is_empty() || name.matches('\\').count() >= 2) {
        return Err(ERROR_INVALID_DATA);
    }
    let mut found = Vec::new();
    if gpu::lists_adapter(class, enumerator, flags) {
        found.push(Device::Display);
    }
    if lists_monitor(class, enumerator, flags) {
        found.push(Device::Monitor);
    }
    Ok(found)
}

/// `SetupDiOpenDevRegKey`'s key: (scope, key type, access) checked, the
/// device's key opened; a handle or the error.
pub fn dev_reg_key(ctx: &ApiContext, device: Device, scope: u64, key_type: u64, access: u64) -> Result<u32, u32> {
    if !matches!(scope, DICS_FLAG_GLOBAL | DICS_FLAG_CONFIGSPECIFIC) || !matches!(key_type, DIREG_DEV | DIREG_DRV) {
        return Err(ERROR_INVALID_FLAGS);
    }
    if scope == DICS_FLAG_CONFIGSPECIFIC {
        return Err(ERROR_KEY_DOES_NOT_EXIST);
    }
    if access == 0 {
        return Err(ERROR_ACCESS_DENIED);
    }
    let key = if key_type == DIREG_DEV { Key::Hardware } else { Key::Software };
    crate::win32::devnode::open_key(ctx, device, key, false).ok_or(ERROR_KEY_DOES_NOT_EXIST)
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SetupDiDestroyDeviceInfoList" => 1,
        "SetupDiCreateDeviceInfoList" | "SetupDiGetDeviceInfoListClass" | "SetupDiDeleteDeviceInfo" => 2,
        "SetupDiEnumDeviceInfo" => 3,
        "SetupDiGetClassDevsA" | "SetupDiGetClassDevsW" | "SetupDiCreateDeviceInfoListExA" | "SetupDiCreateDeviceInfoListExW"
        | "SetupDiOpenDeviceInterfaceA" | "SetupDiOpenDeviceInterfaceW" => 4,
        "SetupDiEnumDeviceInterfaces" | "SetupDiGetDeviceInstanceIdA" | "SetupDiGetDeviceInstanceIdW" | "SetupDiOpenDeviceInfoA"
        | "SetupDiOpenDeviceInfoW" => 5,
        "SetupDiGetDeviceInterfaceDetailA" | "SetupDiGetDeviceInterfaceDetailW" | "SetupDiOpenDevRegKey" => 6,
        "SetupDiGetClassDevsExA" | "SetupDiGetClassDevsExW" | "SetupDiGetDeviceRegistryPropertyA"
        | "SetupDiGetDeviceRegistryPropertyW" => 7,
        "SetupDiGetDevicePropertyW" => 8,
        _ => return None,
    })
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

fn read_guid(memory: &mut dyn GuestMemory, at: u64) -> Option<[u8; 16]> {
    (at != 0).then(|| memory.read_bytes_at(at, 16)).flatten().and_then(|guid| <[u8; 16]>::try_from(guid.as_slice()).ok())
}

/// The text at `at`, an A or a W function's.
fn read_text(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Option<String> {
    (at != 0).then(|| {
        if wide {
            String::from_utf16_lossy(&unicode::read_wstr_at(memory, at))
        } else {
            String::from_utf16_lossy(&unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, at)))
        }
    })
}

/// `text` as an A or a W function gives it, with its terminator.
fn text_bytes(text: &str, wide: bool) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    if wide { units.iter().flat_map(|u| u.to_le_bytes()).collect() } else { unicode::wide_to_ansi(&units) }
}

/// The Reserved value of the SP_DEVINFO_DATA or SP_DEVICE_INTERFACE_DATA
/// at `data`, if its `cbSize` is right.
fn reserved(memory: &mut dyn GuestMemory, data: u64, size: u32) -> Option<u32> {
    if data == 0 || memory.read_u32_at(data) != Some(size) {
        return None;
    }
    memory.read_ptr_at(data + 24).and_then(|value| u32::try_from(value).ok())
}

/// A device's SP_DEVINFO_DATA at `data`.
fn write_device(memory: &mut dyn GuestMemory, data: u64, token: u32, device: Device) {
    let _ = memory.write_bytes_at(data + 4, &device.class());
    let _ = memory.write_u32_at(data + 20, device.devinst());
    let _ = memory.write_ptr_at(data + 24, u64::from(token));
}

/// A device's interface's SP_DEVICE_INTERFACE_DATA at `data`.
fn write_interface(memory: &mut dyn GuestMemory, data: u64, token: u32, class: [u8; 16]) {
    let _ = memory.write_bytes_at(data + 4, &class);
    let _ = memory.write_u32_at(data + 20, SPINT_ACTIVE);
    let _ = memory.write_ptr_at(data + 24, u64::from(token | INTERFACE_TOKEN));
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let done = |value: u64| Some(ApiOutcome::wide(value, count));
    let fail = |code: u32| {
        set_error(ctx, code);
        Some(ApiOutcome::wide(0, count))
    };
    let succeed = || {
        set_error(ctx, 0);
        Some(ApiOutcome::wide(1, count))
    };
    let wide = name.ends_with('W');
    let size = data_size(memory.ptr_size());
    // The set a handle names: its handle, devices and class.
    let lookup = |value: u64| set_handle(value).and_then(|h| with_sets(ctx, |sets| sets.sets.get(&h).map(|s| (h, s.devices.clone(), s.class))));
    // The device of a set an SP_DEVINFO_DATA names.
    let device_of = |devices: &[(u32, Device)], token: Option<u32>| token.and_then(|t| devices.iter().find(|(own, _)| *own == t).copied());
    match name {
        // (class GUID, enumerator, parent window, flags[, set to add to,
        // machine, reserved]). A machine name is taken as this one.
        "SetupDiGetClassDevsA" | "SetupDiGetClassDevsW" | "SetupDiGetClassDevsExA" | "SetupDiGetClassDevsExW" => {
            let class = read_guid(memory, arg(0));
            let enumerator = read_text(memory, arg(1), wide);
            let flags = arg(3) as u32;
            let into = if name.contains("Ex") && arg(4) != 0 {
                match lookup(arg(4)) {
                    Some((handle, _, _)) => Some(handle),
                    None => {
                        set_error(ctx, ERROR_INVALID_HANDLE);
                        return done(INVALID_HANDLE);
                    }
                }
            } else {
                None
            };
            match class_devs(class, enumerator.as_deref(), flags) {
                Err(code) => {
                    set_error(ctx, code);
                    done(INVALID_HANDLE)
                }
                Ok(devices) => {
                    let own_class = class.filter(|_| flags & (DIGCF_ALLCLASSES | DIGCF_DEVICEINTERFACE) == 0);
                    let handle = with_sets(ctx, |sets| {
                        let handle = into.unwrap_or_else(|| sets.make(own_class));
                        for device in devices {
                            let _ = sets.add(handle, device);
                        }
                        handle
                    });
                    set_error(ctx, 0);
                    done(u64::from(handle))
                }
            }
        }
        // (class GUID, parent window[, machine, reserved])
        "SetupDiCreateDeviceInfoList" | "SetupDiCreateDeviceInfoListExA" | "SetupDiCreateDeviceInfoListExW" => {
            let class = read_guid(memory, arg(0));
            let handle = with_sets(ctx, |sets| sets.make(class));
            set_error(ctx, 0);
            done(u64::from(handle))
        }
        "SetupDiDestroyDeviceInfoList" => {
            let gone = set_handle(arg(0)).is_some_and(|h| with_sets(ctx, |sets| sets.sets.remove(&h).is_some()));
            if gone { succeed() } else { fail(ERROR_INVALID_HANDLE) }
        }
        // (set, &class GUID)
        "SetupDiGetDeviceInfoListClass" => match lookup(arg(0)) {
            None => fail(ERROR_INVALID_HANDLE),
            Some((_, _, None)) => fail(ERROR_NO_ASSOCIATED_CLASS),
            Some((_, _, Some(class))) => {
                if memory.write_bytes_at(arg(1), &class).is_none() {
                    return fail(ERROR_INVALID_USER_BUFFER);
                }
                succeed()
            }
        },
        // (set, index, SP_DEVINFO_DATA: size, class GUID, DevInst, Reserved)
        "SetupDiEnumDeviceInfo" => {
            let Some((_, devices, _)) = lookup(arg(0)) else { return fail(ERROR_INVALID_HANDLE) };
            if devices.is_empty() {
                return fail(ERROR_NO_MORE_ITEMS);
            }
            let data = arg(2);
            if data == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            if memory.read_u32_at(data) != Some(size) {
                return fail(ERROR_INVALID_USER_BUFFER);
            }
            let Some(&(token, device)) = usize::try_from(arg(1)).ok().and_then(|i| devices.get(i)) else { return fail(ERROR_NO_MORE_ITEMS) };
            write_device(memory, data, token, device);
            succeed()
        }
        // (set, SP_DEVINFO_DATA or NULL, interface class GUID, index,
        // SP_DEVICE_INTERFACE_DATA: size, class GUID, flags, Reserved)
        "SetupDiEnumDeviceInterfaces" => {
            let Some((_, devices, _)) = lookup(arg(0)) else { return fail(ERROR_INVALID_HANDLE) };
            if devices.is_empty() {
                return fail(ERROR_NO_MORE_ITEMS);
            }
            let (data, class) = (arg(4), read_guid(memory, arg(2)));
            let Some(class) = class.filter(|_| data != 0) else { return fail(ERROR_INVALID_PARAMETER) };
            if memory.read_u32_at(data) != Some(size) {
                return fail(ERROR_INVALID_USER_BUFFER);
            }
            // The devices asked about (one, or all of the set), each with
            // its one interface if it is of the class.
            let of: Vec<(u32, Device)> = if arg(1) != 0 { device_of(&devices, reserved(memory, arg(1), size)).into_iter().collect() } else { devices };
            let found: Vec<u32> = of.into_iter().filter(|(_, d)| d.has_interface(class)).map(|(token, _)| token).collect();
            let Some(&token) = usize::try_from(arg(3)).ok().and_then(|i| found.get(i)) else { return fail(ERROR_NO_MORE_ITEMS) };
            write_interface(memory, data, token, class);
            succeed()
        }
        // (set, SP_DEVICE_INTERFACE_DATA, detail, detail size, &size
        // needed, SP_DEVINFO_DATA or NULL)
        "SetupDiGetDeviceInterfaceDetailA" | "SetupDiGetDeviceInterfaceDetailW" => {
            let Some((_, devices, _)) = lookup(arg(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let token = reserved(memory, arg(1), size).filter(|t| t & INTERFACE_TOKEN != 0).map(|t| t & !INTERFACE_TOKEN);
            let Some((token, device)) = device_of(&devices, token) else { return fail(ERROR_INVALID_PARAMETER) };
            let Some((_, path, _)) = device.interface() else { return fail(ERROR_INVALID_PARAMETER) };
            let (detail, room, info) = (arg(2), arg(3), arg(5));
            if info != 0 && memory.read_u32_at(info) != Some(size) {
                return fail(ERROR_INVALID_USER_BUFFER);
            }
            if detail == 0 && room != 0 {
                return fail(ERROR_INVALID_USER_BUFFER);
            }
            if detail != 0 && memory.read_u32_at(detail) != Some(detail_size(memory.ptr_size(), wide)) {
                return fail(ERROR_INVALID_USER_BUFFER);
            }
            let needed = detail_needed(path, wide);
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), needed);
            }
            if info != 0 {
                write_device(memory, info, token, device);
            }
            if detail == 0 || room < u64::from(needed) {
                return fail(ERROR_INSUFFICIENT_BUFFER);
            }
            let _ = memory.write_bytes_at(detail + 4, &text_bytes(path, wide));
            succeed()
        }
        // (set, interface path, flags, SP_DEVICE_INTERFACE_DATA or NULL):
        // the interface, and its device in the set (once; with
        // DIODI_NO_ADD only one the set has).
        "SetupDiOpenDeviceInterfaceA" | "SetupDiOpenDeviceInterfaceW" => {
            let Some((handle, _, _)) = lookup(arg(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let data = arg(3);
            if data != 0 && memory.read_u32_at(data) != Some(size) {
                return fail(ERROR_INVALID_USER_BUFFER);
            }
            if arg(2) & !DIODI_NO_ADD != 0 {
                return fail(ERROR_INVALID_FLAGS);
            }
            let path = read_text(memory, arg(1), wide).unwrap_or_default();
            let Some(device) = Device::of_interface_path(&path) else { return fail(ERROR_NO_SUCH_DEVICE_INTERFACE) };
            let token = if arg(2) & DIODI_NO_ADD != 0 {
                with_sets(ctx, |sets| sets.find(handle, device))
            } else {
                Some(with_sets(ctx, |sets| sets.open(handle, device)))
            };
            let Some(token) = token else { return fail(ERROR_NO_SUCH_DEVICE_INTERFACE) };
            if data != 0 {
                let class = device.interface().map_or([0; 16], |(class, _, _)| gpu::guid_bytes(class));
                write_interface(memory, data, token, class);
            }
            succeed()
        }
        // (set, instance ID, parent window, flags, SP_DEVINFO_DATA or
        // NULL): the device, in the set once. An empty or NULL ID is the
        // root's.
        "SetupDiOpenDeviceInfoA" | "SetupDiOpenDeviceInfoW" => {
            let Some((handle, _, class)) = lookup(arg(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let data = arg(4);
            if data != 0 && memory.read_u32_at(data) != Some(size) {
                return fail(ERROR_INVALID_USER_BUFFER);
            }
            let id = read_text(memory, arg(1), wide).unwrap_or_default();
            let device = match crate::win32::cfgmgr::locate(Some(&id)) {
                Ok(devinst) => Device::of_devinst(devinst),
                Err(code) if code == crate::win32::cfgmgr::CR_INVALID_DEVICE_ID => return fail(ERROR_INVALID_DEVINST_NAME),
                Err(_) => None,
            };
            let Some(device) = device else { return fail(ERROR_NO_SUCH_DEVINST) };
            if class.is_some_and(|class| class != device.class()) {
                return fail(ERROR_CLASS_MISMATCH);
            }
            let token = with_sets(ctx, |sets| sets.open(handle, device));
            if data != 0 {
                write_device(memory, data, token, device);
            }
            succeed()
        }
        // (set, SP_DEVINFO_DATA): the device out of the set.
        "SetupDiDeleteDeviceInfo" => {
            let Some((handle, _, _)) = lookup(arg(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let Some(token) = reserved(memory, arg(1), size) else { return fail(ERROR_INVALID_PARAMETER) };
            let removed = with_sets(ctx, |sets| {
                let set = sets.sets.get_mut(&handle)?;
                let at = set.devices.iter().position(|&(t, _)| t == token)?;
                Some(set.devices.remove(at))
            });
            if removed.is_some() { succeed() } else { fail(ERROR_INVALID_PARAMETER) }
        }
        // (set, SP_DEVINFO_DATA, buffer, its size in characters, &size
        // needed)
        "SetupDiGetDeviceInstanceIdA" | "SetupDiGetDeviceInstanceIdW" => {
            let Some((_, devices, _)) = lookup(arg(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let Some((_, device)) = device_of(&devices, reserved(memory, arg(1), size)) else { return fail(ERROR_INVALID_PARAMETER) };
            let id = device.instance_id();
            let chars = id.len() as u32 + 1;
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), chars);
            }
            if arg(2) == 0 || arg(3) < u64::from(chars) {
                return fail(ERROR_INSUFFICIENT_BUFFER);
            }
            let _ = memory.write_bytes_at(arg(2), &text_bytes(id, wide));
            succeed()
        }
        // (set, SP_DEVINFO_DATA, property, &type, buffer, buffer size,
        // &size needed)
        "SetupDiGetDeviceRegistryPropertyA" | "SetupDiGetDeviceRegistryPropertyW" => {
            let Some((_, devices, _)) = lookup(arg(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let Some((_, device)) = device_of(&devices, reserved(memory, arg(1), size)) else { return fail(ERROR_INVALID_PARAMETER) };
            let property = arg(2) as u32;
            if property >= SPDRP_MAXIMUM_PROPERTY {
                return fail(ERROR_INVALID_REG_PROPERTY);
            }
            let Some((kind, utf16)) = device.property(property) else { return fail(ERROR_INVALID_DATA) };
            let bytes = if wide {
                utf16
            } else {
                let units: Vec<u16> = utf16.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                unicode::wide_to_ansi(&units)
            };
            let (buffer, room) = (arg(4), arg(5));
            if buffer == 0 && room != 0 {
                return fail(ERROR_INVALID_USER_BUFFER);
            }
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), kind);
            }
            if arg(6) != 0 {
                let _ = memory.write_u32_at(arg(6), bytes.len() as u32);
            }
            if buffer == 0 || room < bytes.len() as u64 {
                return fail(ERROR_INSUFFICIENT_BUFFER);
            }
            let _ = memory.write_bytes_at(buffer, &bytes);
            succeed()
        }
        // (set, SP_DEVINFO_DATA, &DEVPROPKEY, &type, buffer, buffer size,
        // &size needed, flags): `devinfo_prop` (#2261).
        "SetupDiGetDevicePropertyW" => {
            let Some((_, devices, _)) = lookup(arg(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let Some((_, device)) = device_of(&devices, reserved(memory, arg(1), size)) else { return fail(ERROR_INVALID_PARAMETER) };
            if arg(7) as u32 != 0 {
                return fail(ERROR_INVALID_FLAGS);
            }
            if arg(3) == 0 {
                return fail(ERROR_INVALID_USER_BUFFER);
            }
            let key = read_guid(memory, arg(2)).zip(memory.read_u32_at(arg(2) + 16));
            let Some((kind, bytes)) = key.and_then(|(format, pid)| crate::win32::devinfo_prop::property(device, format, pid)) else {
                return fail(crate::win32::devinfo_prop::ERROR_NOT_FOUND);
            };
            let (buffer, room) = (arg(4), arg(5) as u32);
            let _ = memory.write_u32_at(arg(3), kind);
            if arg(6) != 0 {
                let _ = memory.write_u32_at(arg(6), bytes.len() as u32);
            }
            if buffer == 0 || (room as usize) < bytes.len() {
                return fail(ERROR_INSUFFICIENT_BUFFER);
            }
            let _ = memory.write_bytes_at(buffer, &bytes);
            succeed()
        }
        // (set, SP_DEVINFO_DATA, scope, hardware profile, key type,
        // access): Qt 6 reads a monitor's EDID from its DIREG_DEV key.
        "SetupDiOpenDevRegKey" => {
            let Some((_, devices, _)) = lookup(arg(0)) else {
                set_error(ctx, ERROR_INVALID_HANDLE);
                return done(INVALID_HANDLE);
            };
            let Some((_, device)) = device_of(&devices, reserved(memory, arg(1), size)) else {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return done(INVALID_HANDLE);
            };
            match dev_reg_key(ctx, device, arg(2), arg(4), arg(5)) {
                Ok(key) => {
                    set_error(ctx, 0);
                    done(u64::from(key))
                }
                Err(code) => {
                    set_error(ctx, code);
                    done(INVALID_HANDLE)
                }
            }
        }
        _ => None,
    }
}
