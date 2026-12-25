//! CFGMGR32's device tree and lists (#2071, #2118): the root, the display
//! device (`gpu`) under it and the monitor (`monitor`) under that
//! (`devnode`), their interfaces and their registry keys.
//!
//! What Windows answers, measured on GitHub's Windows Server 2022 and
//! 2025 runners, 32- and 64-bit (scripts/windows-oracle/dev2071.c and
//! dev2118.c, replayed by `devinfo_tests` and `devinfo_open_tests`):
//!
//! - a list (`CM_Get_Device_ID_List`, `CM_Get_Device_Interface_List`)
//!   is its strings, each with its terminator, and one terminator more:
//!   an empty one is a single NUL (size 1), CR_SUCCESS. Too small a
//!   buffer is CR_BUFFER_SMALL, a size of 0 or a NULL out
//!   CR_INVALID_POINTER. An enumerator nothing has, a class or a service
//!   no device has, an interface class no device has or a device that
//!   is none: an empty list. An instance ID given as the enumerator is
//!   CR_INVALID_FILTER (size 0). A monitor is listed under its class, the
//!   `DISPLAY` enumerator and the `monitor` service;
//! - `CM_Locate_DevNode` finds the root for NULL and a device by its
//!   instance ID whatever its case; a well-formed ID of no device is
//!   CR_NO_SUCH_DEVNODE, text that is no ID (two parts, spaces)
//!   CR_INVALID_DEVICE_ID, the DevInst set to 0 for both;
//! - `CM_Get_Device_ID` gives the ID in upper case (the root's
//!   `HTREE\ROOT\0`) in a buffer of at least its length: the terminator
//!   only where there is room; a shorter one is CR_BUFFER_SMALL, a
//!   DevInst that is none CR_INVALID_DEVNODE. `CM_Get_Device_ID_Size`:
//!   its length without the terminator;
//! - the root has no parent, a monitor no child (both
//!   CR_NO_SUCH_DEVNODE); the display device's parent is the root;
//! - `CM_Open_DevNode_Key` opens a device's hardware key (`Device
//!   Parameters` under its Enum key, `CM_REGISTRY_HARDWARE`) or its driver
//!   key (`CM_REGISTRY_SOFTWARE`), whatever the hardware profile. A
//!   DevInst that is none (0 too) is CR_INVALID_DEVNODE, a NULL out
//!   CR_INVALID_POINTER, a flag past `CM_REGISTRY_CONFIG` (0x8, 0x1000)
//!   CR_INVALID_FLAG, a disposition past `RegDisposition_OpenExisting`
//!   CR_INVALID_DATA, `CM_REGISTRY_USER` or `CM_REGISTRY_CONFIG` and a key
//!   that is not there (the root's: it has no driver; its hardware key
//!   until `RegDisposition_OpenAlways` makes it) CR_NO_SUCH_REGISTRY_KEY.
//!   Every failure with an out sets it to NULL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::devnode::{Device, Key};
use crate::win32::{gpu, monitor, unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const CR_SUCCESS: u64 = 0;
const CR_INVALID_POINTER: u64 = 0x3;
const CR_INVALID_FLAG: u64 = 0x4;
const CR_INVALID_DEVNODE: u64 = 0x5;
const CR_NO_SUCH_DEVNODE: u64 = 0xD;
const CR_BUFFER_SMALL: u64 = 0x1A;
pub const CR_INVALID_DEVICE_ID: u64 = 0x1E;
const CR_INVALID_DATA: u64 = 0x1F;
const CR_INVALID_FILTER: u64 = 0x25;
const CR_NO_SUCH_REGISTRY_KEY: u64 = 0x2E;

const CM_GETIDLIST_FILTER_ENUMERATOR: u32 = 0x1;
const CM_GETIDLIST_FILTER_SERVICE: u32 = 0x2;
const CM_GETIDLIST_FILTER_CLASS: u32 = 0x200;
/// The relations filters (ejection, removal, power, bus, ...): OTW's
/// devices have none.
const CM_GETIDLIST_FILTER_RELATIONS: u32 = 0x4 | 0x8 | 0x10 | 0x20 | 0x40 | 0x80;

/// `CM_Open_DevNode_Key`'s flags: the software key, the user's and the
/// hardware profile's (the hardware key is 0).
const CM_REGISTRY_SOFTWARE: u32 = 0x1;
const CM_REGISTRY_USER: u32 = 0x100;
const CM_REGISTRY_CONFIG: u32 = 0x200;
/// `RegDisposition_OpenAlways` (0) and `RegDisposition_OpenExisting` (1).
const REG_DISPOSITION_OPEN_EXISTING: u64 = 1;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CM_Get_Device_ID_List_SizeA" | "CM_Get_Device_ID_List_SizeW" | "CM_Locate_DevNodeA" | "CM_Locate_DevNodeW"
        | "CM_Get_Device_ID_Size" | "CM_Get_Parent" | "CM_Get_Child" | "CM_Get_Sibling" => 3,
        "CM_Get_Device_ID_ListA" | "CM_Get_Device_ID_ListW" | "CM_Get_Device_Interface_List_SizeA"
        | "CM_Get_Device_Interface_List_SizeW" | "CM_Get_Device_IDA" | "CM_Get_Device_IDW" | "CM_Get_DevNode_Status" => 4,
        "CM_Get_Device_Interface_ListA" | "CM_Get_Device_Interface_ListW" => 5,
        "CM_Open_DevNode_Key" => 6,
        _ => return None,
    })
}

/// `CM_Locate_DevNode`'s answer for an ID: its DevInst or a CONFIGRET.
pub fn locate(id: Option<&str>) -> Result<u32, u64> {
    let Some(id) = id.filter(|id| !id.is_empty()) else { return Ok(Device::Root.devinst()) };
    if id.split('\\').count() != 3 || id.chars().any(|c| c <= ' ') {
        return Err(CR_INVALID_DEVICE_ID);
    }
    Device::of_id(id).map(Device::devinst).ok_or(CR_NO_SUCH_DEVNODE)
}

/// The device IDs `CM_Get_Device_ID_List` gives for a filter, or a
/// CONFIGRET.
pub fn id_list(filter: Option<&str>, flags: u32) -> Result<Vec<&'static str>, u64> {
    let (display, monitor) = (Device::Display.listed_id(), Device::Monitor.listed_id());
    let text = filter.unwrap_or("");
    let one = |known: &[(&str, &'static str)]| -> Vec<&'static str> {
        known.iter().filter(|(name, _)| text.eq_ignore_ascii_case(name)).map(|(_, id)| *id).collect()
    };
    if flags & CM_GETIDLIST_FILTER_RELATIONS != 0 {
        return Ok(Vec::new());
    }
    if flags & CM_GETIDLIST_FILTER_ENUMERATOR != 0 {
        if text.contains('\\') {
            return Err(CR_INVALID_FILTER);
        }
        return Ok(one(&[("ROOT", display), (monitor::ENUMERATOR, monitor)]));
    }
    if flags & CM_GETIDLIST_FILTER_SERVICE != 0 {
        return Ok(one(&[("BasicDisplay", display), (monitor::SERVICE, monitor)]));
    }
    if flags & CM_GETIDLIST_FILTER_CLASS != 0 {
        return Ok(one(&[(gpu::SYSTEM_CLASS, display), (monitor::CLASS, monitor)]));
    }
    Ok(Device::ALL.into_iter().map(Device::listed_id).collect())
}

/// The interface paths `CM_Get_Device_Interface_List` gives: those of the
/// class, of one device or all.
pub fn interface_list(class: Option<[u8; 16]>, device: Option<&str>) -> Vec<&'static str> {
    Device::ALL
        .into_iter()
        .filter(|d| device.is_none_or(|id| id.is_empty() || id.eq_ignore_ascii_case(d.instance_id())))
        .filter(|d| class.is_some_and(|guid| d.has_interface(guid)))
        .filter_map(|d| d.interface().map(|(_, _, listed)| listed))
        .collect()
}

/// `CM_Open_DevNode_Key(DevInst, access, profile, disposition, &key,
/// flags)`'s answer: the key's handle or a CONFIGRET.
pub fn open_devnode_key(ctx: &ApiContext, devinst: u32, disposition: u64, has_out: bool, flags: u32) -> Result<u32, u64> {
    let device = Device::of_devinst(devinst).ok_or(CR_INVALID_DEVNODE)?;
    if !has_out {
        return Err(CR_INVALID_POINTER);
    }
    if flags & !(CM_REGISTRY_SOFTWARE | CM_REGISTRY_USER | CM_REGISTRY_CONFIG) != 0 {
        return Err(CR_INVALID_FLAG);
    }
    if disposition > REG_DISPOSITION_OPEN_EXISTING {
        return Err(CR_INVALID_DATA);
    }
    if flags & (CM_REGISTRY_USER | CM_REGISTRY_CONFIG) != 0 {
        return Err(CR_NO_SUCH_REGISTRY_KEY);
    }
    let key = if flags & CM_REGISTRY_SOFTWARE != 0 { Key::Software } else { Key::Hardware };
    let create = disposition != REG_DISPOSITION_OPEN_EXISTING;
    crate::win32::devnode::open_key(ctx, device, key, create).ok_or(CR_NO_SUCH_REGISTRY_KEY)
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

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let done = |value: u64| Some(ApiOutcome::wide(value, count));
    let wide = name.ends_with('W');
    let device = |devinst: u64| u32::try_from(devinst).ok().and_then(Device::of_devinst);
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
            let Some(device) = device(arg(0)) else { return done(CR_INVALID_DEVNODE) };
            if arg(1) == 0 {
                return done(CR_INVALID_POINTER);
            }
            let mut units: Vec<u16> = device.instance_id().encode_utf16().collect();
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
            let Some(device) = device(arg(1)) else { return done(CR_INVALID_DEVNODE) };
            if arg(0) == 0 {
                return done(CR_INVALID_POINTER);
            }
            let _ = memory.write_u32_at(arg(0), device.instance_id().len() as u32);
            done(CR_SUCCESS)
        }
        // (&status, &problem, DevInst, flags)
        "CM_Get_DevNode_Status" => {
            let Some(device) = device(arg(2)) else { return done(CR_INVALID_DEVNODE) };
            if arg(0) == 0 || arg(1) == 0 {
                return done(CR_INVALID_POINTER);
            }
            let _ = memory.write_u32_at(arg(0), device.status());
            let _ = memory.write_u32_at(arg(1), 0);
            done(CR_SUCCESS)
        }
        // (&DevInst, DevInst, flags)
        "CM_Get_Parent" | "CM_Get_Child" | "CM_Get_Sibling" => {
            let Some(of) = device(arg(1)) else { return done(CR_INVALID_DEVNODE) };
            if arg(0) == 0 {
                return done(CR_INVALID_POINTER);
            }
            let found = match name {
                "CM_Get_Parent" => of.parent(),
                "CM_Get_Child" => of.child(),
                // Each device is its parent's only child.
                _ => None,
            };
            let _ = memory.write_u32_at(arg(0), found.map_or(0, Device::devinst));
            done(if found.is_some() { CR_SUCCESS } else { CR_NO_SUCH_DEVNODE })
        }
        // (DevInst, access, hardware profile, disposition, &key, flags):
        // libvpl (OBS Studio) opens display adapters' driver keys so.
        "CM_Open_DevNode_Key" => {
            let out = arg(4);
            let devinst = u32::try_from(arg(0)).unwrap_or(0);
            match open_devnode_key(ctx, devinst, arg(3), out != 0, arg(5) as u32) {
                Ok(key) => {
                    let _ = memory.write_ptr_at(out, u64::from(key));
                    done(CR_SUCCESS)
                }
                Err(code) => {
                    if out != 0 {
                        let _ = memory.write_ptr_at(out, 0);
                    }
                    done(code)
                }
            }
        }
        _ => None,
    }
}
