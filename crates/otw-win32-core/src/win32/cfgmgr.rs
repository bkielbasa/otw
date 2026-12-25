//! CFGMGR32's device tree and lists (#2071): the root and OTW's one
//! device under it, the display device (`gpu`, `devinfo`), and its
//! display adapter interface.
//!
//! What Windows answers, measured on GitHub's Windows Server 2022 and
//! 2025 runners, 32- and 64-bit (scripts/windows-oracle/dev2071.c,
//! replayed by `devinfo_tests`):
//!
//! - a list (`CM_Get_Device_ID_List`, `CM_Get_Device_Interface_List`)
//!   is its strings, each with its terminator, and one terminator more:
//!   an empty one is a single NUL (size 1), CR_SUCCESS. Too small a
//!   buffer is CR_BUFFER_SMALL, a size of 0 or a NULL out
//!   CR_INVALID_POINTER. An enumerator nothing has, a class or a service
//!   no device has, an interface class no device has or a device that
//!   is none: an empty list. An instance ID given as the enumerator is
//!   CR_INVALID_FILTER (size 0);
//! - `CM_Locate_DevNode` finds the root for NULL and a device by its
//!   instance ID whatever its case; a well-formed ID of no device is
//!   CR_NO_SUCH_DEVNODE, text that is no ID (two parts, spaces)
//!   CR_INVALID_DEVICE_ID, the DevInst set to 0 for both;
//! - `CM_Get_Device_ID` gives the ID in upper case (the root's
//!   `HTREE\ROOT\0`) in a buffer of at least its length: the terminator
//!   only where there is room; a shorter one is CR_BUFFER_SMALL, a
//!   DevInst that is none CR_INVALID_DEVNODE. `CM_Get_Device_ID_Size`:
//!   its length without the terminator;
//! - the root has no parent, the Basic Display Driver no child (both
//!   CR_NO_SUCH_DEVNODE); its parent is the root.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{devinfo, gpu, unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const CR_SUCCESS: u64 = 0;
const CR_INVALID_POINTER: u64 = 0x3;
const CR_INVALID_DEVNODE: u64 = 0x5;
const CR_NO_SUCH_DEVNODE: u64 = 0xD;
const CR_BUFFER_SMALL: u64 = 0x1A;
pub const CR_INVALID_DEVICE_ID: u64 = 0x1E;
const CR_INVALID_FILTER: u64 = 0x25;

const CM_GETIDLIST_FILTER_ENUMERATOR: u32 = 0x1;
const CM_GETIDLIST_FILTER_SERVICE: u32 = 0x2;
const CM_GETIDLIST_FILTER_CLASS: u32 = 0x200;
/// The relations filters (ejection, removal, power, bus, ...): OTW's
/// display device has none.
const CM_GETIDLIST_FILTER_RELATIONS: u32 = 0x4 | 0x8 | 0x10 | 0x20 | 0x40 | 0x80;

/// The root's DevInst (the runners' were 51 to 57: any number).
pub const ROOT_DEVINST: u32 = 2;
/// The root's ID.
pub const ROOT_ID: &str = r"HTREE\ROOT\0";

/// The Basic Display Driver's ID as the lists spell it (its registry
/// key's case; `CM_Get_Device_ID` gives it in upper case).
pub const LISTED_DISPLAY_ID: &str = r"ROOT\BasicDisplay\0000";
/// Its display adapter interface as `CM_Get_Device_Interface_List`
/// spells it (SETUPAPI's detail gives it in lower case).
pub const LISTED_INTERFACE_PATH: &str = r"\\?\ROOT#BasicDisplay#0000#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}";

/// `CM_Get_DevNode_Status`'s (status, problem) of the root and of the
/// Basic Display Driver, as the runners'.
const ROOT_STATUS: u32 = 0x4180_000A;
const DISPLAY_STATUS: u32 = 0x4180_000B;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CM_Get_Device_ID_List_SizeA" | "CM_Get_Device_ID_List_SizeW" | "CM_Locate_DevNodeA" | "CM_Locate_DevNodeW"
        | "CM_Get_Device_ID_Size" | "CM_Get_Parent" | "CM_Get_Child" | "CM_Get_Sibling" => 3,
        "CM_Get_Device_ID_ListA" | "CM_Get_Device_ID_ListW" | "CM_Get_Device_Interface_List_SizeA"
        | "CM_Get_Device_Interface_List_SizeW" | "CM_Get_Device_IDA" | "CM_Get_Device_IDW" | "CM_Get_DevNode_Status" => 4,
        "CM_Get_Device_Interface_ListA" | "CM_Get_Device_Interface_ListW" => 5,
        _ => return None,
    })
}

/// A DevInst's ID.
fn device_id(devinst: u32) -> Option<&'static str> {
    match devinst {
        ROOT_DEVINST => Some(ROOT_ID),
        devinfo::DISPLAY_DEVINST => Some(gpu::INSTANCE_ID),
        _ => None,
    }
}

/// `CM_Locate_DevNode`'s answer for an ID: its DevInst or a CONFIGRET.
pub fn locate(id: Option<&str>) -> Result<u32, u64> {
    let Some(id) = id.filter(|id| !id.is_empty()) else { return Ok(ROOT_DEVINST) };
    if id.split('\\').count() != 3 || id.chars().any(|c| c <= ' ') {
        return Err(CR_INVALID_DEVICE_ID);
    }
    [ROOT_DEVINST, devinfo::DISPLAY_DEVINST]
        .into_iter()
        .find(|&devinst| device_id(devinst).is_some_and(|known| known.eq_ignore_ascii_case(id)))
        .ok_or(CR_NO_SUCH_DEVNODE)
}

/// The device IDs `CM_Get_Device_ID_List` gives for a filter, or a
/// CONFIGRET.
pub fn id_list(filter: Option<&str>, flags: u32) -> Result<Vec<&'static str>, u64> {
    let display = LISTED_DISPLAY_ID;
    let text = filter.unwrap_or("");
    if flags & CM_GETIDLIST_FILTER_RELATIONS != 0 {
        return Ok(Vec::new());
    }
    if flags & CM_GETIDLIST_FILTER_ENUMERATOR != 0 {
        if text.contains('\\') {
            return Err(CR_INVALID_FILTER);
        }
        return Ok(if text.eq_ignore_ascii_case("ROOT") { vec![display] } else { Vec::new() });
    }
    if flags & CM_GETIDLIST_FILTER_SERVICE != 0 {
        return Ok(if text.eq_ignore_ascii_case("BasicDisplay") { vec![display] } else { Vec::new() });
    }
    if flags & CM_GETIDLIST_FILTER_CLASS != 0 {
        return Ok(if text.eq_ignore_ascii_case(gpu::SYSTEM_CLASS) { vec![display] } else { Vec::new() });
    }
    // (The runners list the Basic Display Driver before the root.)
    Ok(vec![display, ROOT_ID])
}

/// The interface paths `CM_Get_Device_Interface_List` gives.
pub fn interface_list(class: Option<[u8; 16]>, device: Option<&str>) -> Vec<&'static str> {
    let of_display = device.is_none_or(|id| id.is_empty() || id.eq_ignore_ascii_case(gpu::INSTANCE_ID));
    if class == Some(gpu::guid_bytes(devinfo::DISPLAY_ADAPTER_INTERFACE)) && of_display {
        vec![LISTED_INTERFACE_PATH]
    } else {
        Vec::new()
    }
}

/// A list as the A or W function writes it: units (or bytes) with the
/// terminators.
fn list_units(items: &[&str]) -> Vec<u16> {
    let mut units = Vec::new();
    for item in items {
        units.extend(item.encode_utf16());
        units.push(0);
    }
    units.push(0);
    units
}

fn encode(units: &[u16], wide: bool) -> Vec<u8> {
    if wide { units.iter().flat_map(|u| u.to_le_bytes()).collect() } else { unicode::wide_to_ansi(units) }
}

fn read_text(memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Option<String> {
    (at != 0).then(|| {
        if wide {
            String::from_utf16_lossy(&unicode::read_wstr_at(memory, at))
        } else {
            String::from_utf16_lossy(&unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, at)))
        }
    })
}

/// Write a list into a buffer of `room` characters.
fn write_list(memory: &mut dyn GuestMemory, buffer: u64, room: u64, units: &[u16], wide: bool) -> u64 {
    if buffer == 0 || room == 0 {
        return CR_INVALID_POINTER;
    }
    if room < units.len() as u64 {
        return CR_BUFFER_SMALL;
    }
    let _ = memory.write_bytes_at(buffer, &encode(units, wide));
    CR_SUCCESS
}

pub fn call(_ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let done = |value: u64| Some(ApiOutcome::wide(value, count));
    let wide = name.ends_with('W');
    match name {
        // (&size, filter, flags)
        "CM_Get_Device_ID_List_SizeA" | "CM_Get_Device_ID_List_SizeW" => {
            if arg(0) == 0 {
                return done(CR_INVALID_POINTER);
            }
            let filter = read_text(memory, arg(1), wide);
            let (result, size) = match id_list(filter.as_deref(), arg(2) as u32) {
                Ok(items) => (CR_SUCCESS, list_units(&items).len() as u32),
                Err(code) => (code, 0),
            };
            let _ = memory.write_u32_at(arg(0), size);
            done(result)
        }
        // (filter, buffer, its size in characters, flags)
        "CM_Get_Device_ID_ListA" | "CM_Get_Device_ID_ListW" => {
            let filter = read_text(memory, arg(0), wide);
            match id_list(filter.as_deref(), arg(3) as u32) {
                Ok(items) => done(write_list(memory, arg(1), arg(2), &list_units(&items), wide)),
                Err(code) => done(code),
            }
        }
        // (&size, interface class, device ID, flags)
        "CM_Get_Device_Interface_List_SizeA" | "CM_Get_Device_Interface_List_SizeW" => {
            if arg(0) == 0 {
                return done(CR_INVALID_POINTER);
            }
            let class = memory.read_bytes_at(arg(1), 16).and_then(|g| <[u8; 16]>::try_from(g.as_slice()).ok()).filter(|_| arg(1) != 0);
            let device = read_text(memory, arg(2), wide);
            let size = list_units(&interface_list(class, device.as_deref())).len() as u32;
            let _ = memory.write_u32_at(arg(0), size);
            done(CR_SUCCESS)
        }
        // (interface class, device ID, buffer, its size in characters,
        // flags)
        "CM_Get_Device_Interface_ListA" | "CM_Get_Device_Interface_ListW" => {
            let class = memory.read_bytes_at(arg(0), 16).and_then(|g| <[u8; 16]>::try_from(g.as_slice()).ok()).filter(|_| arg(0) != 0);
            let device = read_text(memory, arg(1), wide);
            let units = list_units(&interface_list(class, device.as_deref()));
            done(write_list(memory, arg(2), arg(3), &units, wide))
        }
        // (&DevInst, device ID, flags)
        "CM_Locate_DevNodeA" | "CM_Locate_DevNodeW" => {
            if arg(0) == 0 {
                return done(CR_INVALID_POINTER);
            }
            let id = read_text(memory, arg(1), wide);
            let (result, devinst) = match locate(id.as_deref()) {
                Ok(devinst) => (CR_SUCCESS, devinst),
                Err(code) => (code, 0),
            };
            let _ = memory.write_u32_at(arg(0), devinst);
            done(result)
        }
        // (DevInst, buffer, its size in characters, flags)
        "CM_Get_Device_IDA" | "CM_Get_Device_IDW" => {
            let Some(id) = device_id(arg(0) as u32) else { return done(CR_INVALID_DEVNODE) };
            if arg(1) == 0 {
                return done(CR_INVALID_POINTER);
            }
            let mut units: Vec<u16> = id.encode_utf16().collect();
            if arg(2) < units.len() as u64 {
                return done(CR_BUFFER_SMALL);
            }
            if arg(2) > units.len() as u64 {
                units.push(0);
            }
            let _ = memory.write_bytes_at(arg(1), &encode(&units, wide));
            done(CR_SUCCESS)
        }
        // (&length, DevInst, flags)
        "CM_Get_Device_ID_Size" => {
            let Some(id) = device_id(arg(1) as u32) else { return done(CR_INVALID_DEVNODE) };
            if arg(0) == 0 {
                return done(CR_INVALID_POINTER);
            }
            let _ = memory.write_u32_at(arg(0), id.len() as u32);
            done(CR_SUCCESS)
        }
        // (&status, &problem, DevInst, flags)
        "CM_Get_DevNode_Status" => {
            let status = match arg(2) as u32 {
                ROOT_DEVINST => ROOT_STATUS,
                devinfo::DISPLAY_DEVINST => DISPLAY_STATUS,
                _ => return done(CR_INVALID_DEVNODE),
            };
            if arg(0) == 0 || arg(1) == 0 {
                return done(CR_INVALID_POINTER);
            }
            let _ = memory.write_u32_at(arg(0), status);
            let _ = memory.write_u32_at(arg(1), 0);
            done(CR_SUCCESS)
        }
        // (&DevInst, DevInst, flags)
        "CM_Get_Parent" | "CM_Get_Child" | "CM_Get_Sibling" => {
            let of = arg(1) as u32;
            if device_id(of).is_none() {
                return done(CR_INVALID_DEVNODE);
            }
            if arg(0) == 0 {
                return done(CR_INVALID_POINTER);
            }
            let found = match (name, of) {
                ("CM_Get_Parent", devinfo::DISPLAY_DEVINST) => Some(ROOT_DEVINST),
                ("CM_Get_Child", ROOT_DEVINST) => Some(devinfo::DISPLAY_DEVINST),
                _ => None,
            };
            let _ = memory.write_u32_at(arg(0), found.unwrap_or(0));
            done(if found.is_some() { CR_SUCCESS } else { CR_NO_SUCH_DEVNODE })
        }
        _ => None,
    }
}
