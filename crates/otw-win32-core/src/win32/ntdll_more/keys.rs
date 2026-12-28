//! The run-time library's registry functions (RtlQueryRegistryValues and
//! its like) and the native value and key calls OTW had not, over
//! ADVAPI32's, as Windows answered `ntdll2255 key` where the
//! documentation leaves something open:
//!
//! - RtlWriteRegistryValue makes the key it writes to; the others say
//!   STATUS_OBJECT_NAME_NOT_FOUND for one that is not there.
//! - RtlQueryRegistryValues expands a REG_EXPAND_SZ value and gives it as
//!   a REG_SZ one, and calls once for each string of a REG_MULTI_SZ one:
//!   for its empty last string too when the value was asked for by name,
//!   not when all values were. A string's default of length 0 is
//!   measured. Of RTL_QUERY_REGISTRY_DIRECT, a string the UNICODE_STRING
//!   has no room for is left out, and that is no error.
//! - NtRenameKey: a name that is empty or a path is
//!   STATUS_INVALID_PARAMETER, a sibling's STATUS_CANNOT_DELETE.
//!
//! (OTW's key handles do not keep the access they were opened with, so
//! NtDeleteValueKey and NtRenameKey do not refuse a read-only one, which
//! on Windows is STATUS_ACCESS_DENIED.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::registry::native;
use crate::win32::unicode::read_wstr_at;

const ADVAPI: &str = "ADVAPI32.dll";
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const STATUS_CANNOT_DELETE: u32 = 0xC000_0121;
const STATUS_KEY_DELETED: u32 = 0xC000_017C;

const HKEY_CURRENT_USER: u64 = 0x8000_0001;
const HKEY_LOCAL_MACHINE: u64 = 0x8000_0002;
const HKEY_USERS: u64 = 0x8000_0003;
const KEY_READ: u64 = 0x2_0019;
const KEY_ALL_ACCESS: u64 = 0xF_003F;

const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
const REG_MULTI_SZ: u32 = 7;

/// RTL_REGISTRY_*: the path is a handle, or may be missing.
const RTL_REGISTRY_HANDLE: u32 = 0x4000_0000;
const RTL_REGISTRY_OPTIONAL: u32 = 0x8000_0000;

/// RTL_QUERY_REGISTRY_*.
const SUBKEY: u32 = 1;
const TOPKEY: u32 = 2;
const REQUIRED: u32 = 4;
const NOVALUE: u32 = 8;
const NOEXPAND: u32 = 0x10;
const DIRECT: u32 = 0x20;
const DELETE: u32 = 0x40;
const TYPECHECK: u32 = 0x100;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NtFlushKey" => 1,
        "RtlCheckRegistryKey" | "RtlCreateRegistryKey" | "NtDeleteValueKey" | "NtRenameKey" => 2,
        "RtlDeleteRegistryValue" => 3,
        "RtlQueryRegistryValues" | "RtlQueryRegistryValuesEx" => 5,
        "RtlWriteRegistryValue" => 6,
        _ => return None,
    })
}

/// A registry error's status.
fn status_of_key(error: u32) -> u32 {
    match error {
        1018 => STATUS_KEY_DELETED,
        error => status_of(error),
    }
}

/// The predefined key and the path under it of `path` relative to
/// `relative` (RTL_REGISTRY_ABSOLUTE, _SERVICES, _CONTROL, _WINDOWS_NT,
/// _DEVICEMAP, _USER).
pub fn place(relative: u32, path: &str) -> Result<(u64, String), u32> {
    let base = match relative {
        0 => {
            let under = |root: &str| {
                let start = path.get(..root.len()).filter(|start| start.eq_ignore_ascii_case(root))?;
                let rest = &path[start.len()..];
                (rest.is_empty() || rest.starts_with('\\')).then(|| rest.trim_start_matches('\\').to_owned())
            };
            return under("\\Registry\\Machine")
                .map(|rest| (HKEY_LOCAL_MACHINE, rest))
                .or_else(|| under("\\Registry\\User").map(|rest| (HKEY_USERS, rest)))
                .ok_or(if path.starts_with('\\') { STATUS_OBJECT_NAME_NOT_FOUND } else { STATUS_OBJECT_PATH_SYNTAX_BAD });
        }
        1 => "System\\CurrentControlSet\\Services",
        2 => "System\\CurrentControlSet\\Control",
        3 => "Software\\Microsoft\\Windows NT\\CurrentVersion",
        4 => "Hardware\\DeviceMap",
        5 => return Ok((HKEY_CURRENT_USER, path.trim_start_matches('\\').to_owned())),
        _ => return Err(STATUS_INVALID_PARAMETER),
    };
    Ok((HKEY_LOCAL_MACHINE, if path.is_empty() { base.to_owned() } else { format!("{base}\\{path}") }))
}

/// An open key, and whether it is closed after its use.
#[derive(Clone, Copy)]
struct Key(u64, bool);

fn close(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: Key) {
    if key.1 {
        win32(ctx, memory, ADVAPI, "RegCloseKey", &[key.0]);
    }
}

/// `name` under the open (or predefined) key `parent`.
fn open_under(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u64, name: &str, create: bool, access: u64) -> Result<Key, u32> {
    let text = alloc_wide(ctx, memory, &name.encode_utf16().collect::<Vec<u16>>());
    let out = alloc(ctx, 8);
    let error = if create {
        win32(ctx, memory, ADVAPI, "RegCreateKeyExW", &[parent, text.into(), 0, 0, 0, access, 0, out.into(), 0])
    } else {
        win32(ctx, memory, ADVAPI, "RegOpenKeyExW", &[parent, text.into(), 0, access, out.into()])
    } as u32;
    let key = memory.read_ptr_at(out.into()).unwrap_or(0);
    free(ctx, out);
    free(ctx, text);
    if error == 0 { Ok(Key(key, true)) } else { Err(status_of_key(error)) }
}

/// The key an Rtl function's first two arguments name.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, relative: u32, path: u64, create: bool, access: u64) -> Result<Key, u32> {
    if relative & RTL_REGISTRY_HANDLE != 0 {
        return Ok(Key(path, false));
    }
    let text = if path == 0 { String::new() } else { String::from_utf16_lossy(&read_wstr_at(memory, path)) };
    let (root, under) = place(relative & !RTL_REGISTRY_OPTIONAL, &text)?;
    open_under(ctx, memory, root, &under, create, access)
}

fn delete_value(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u64, name: &[u16]) -> u32 {
    let text = alloc_wide(ctx, memory, name);
    let error = win32(ctx, memory, ADVAPI, "RegDeleteValueW", &[key, text.into()]) as u32;
    free(ctx, text);
    status_of_key(error)
}

fn units_of(bytes: &[u8]) -> Vec<u16> {
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn terminated(units: &[u16]) -> Vec<u8> {
    let mut bytes = wide_bytes(units);
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// What the query's function is called with for one value: types and
/// data. `last`: a multiple string's empty last string too.
pub fn pieces(kind: u32, data: &[u8], last: bool, expand: impl FnOnce(&[u16]) -> Vec<u16>) -> Vec<(u32, Vec<u8>)> {
    match kind {
        REG_EXPAND_SZ => {
            let units = units_of(data);
            let text = units.split(|&unit| unit == 0).next().unwrap_or(&[]);
            vec![(REG_SZ, terminated(&expand(text)))]
        }
        REG_MULTI_SZ => {
            let mut out = Vec::new();
            for text in units_of(data).split(|&unit| unit == 0) {
                if !text.is_empty() || last {
                    out.push((REG_SZ, terminated(text)));
                }
                if text.is_empty() {
                    break;
                }
            }
            out
        }
        _ => vec![(kind, data.to_vec())],
    }
}

/// RTL_QUERY_REGISTRY_DIRECT: the value itself at `target`.
fn give_direct(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u64, kind: u32, data: &[u8]) {
    if matches!(kind, REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ) {
        let length = data.len() - if data.ends_with(&[0, 0]) { 2 } else { 0 };
        let (_, maximum, buffer) = counted(memory, target);
        if data.len() > 0xFFFF {
            return;
        }
        if buffer == 0 {
            let made = alloc(ctx, data.len());
            let _ = memory.write_bytes(made, data);
            set_counted(memory, target, length as u16, data.len() as u16, made.into());
        } else if data.len() <= usize::from(maximum) {
            let _ = memory.write_bytes_at(buffer, data);
            write_u16(memory, target, length as u16);
        }
        return;
    }
    if data.len() <= 4 {
        let _ = memory.write_bytes_at(target, data);
        return;
    }
    // The buffer starts with its size: negative, the data alone goes
    // there; else its length and type before it.
    let room = memory.read_u32_at(target).unwrap_or(0) as i32;
    if room < 0 && data.len() <= room.unsigned_abs() as usize {
        let _ = memory.write_bytes_at(target, data);
    } else if room > 0 && data.len() + 8 <= room as usize {
        let _ = memory.write_u32_at(target, data.len() as u32);
        let _ = memory.write_u32_at(target + 4, kind);
        let _ = memory.write_bytes_at(target + 8, data);
    }
}

/// One entry of a query table (RTL_QUERY_REGISTRY_TABLE).
struct Entry {
    routine: u64,
    flags: u32,
    name: u64,
    context: u64,
    default_kind: u32,
    default_data: u64,
    default_length: u32,
}

fn entry(memory: &mut dyn GuestMemory, at: u64) -> Entry {
    let ptr = u64::from(memory.ptr_size());
    let mut whole = |index: u64| memory.read_ptr_at(at + index * ptr).unwrap_or(0);
    let (routine, name, context, default_data) = (whole(0), whole(2), whole(3), whole(5));
    let mut word = |index: u64| memory.read_u32_at(at + index * ptr).unwrap_or(0);
    Entry { routine, flags: word(1), name, context, default_kind: word(4), default_data, default_length: word(6) }
}

/// The default value's data; a string's without a length is measured.
fn default_data(memory: &mut dyn GuestMemory, entry: &Entry, kind: u32) -> Vec<u8> {
    if entry.default_length != 0 || !matches!(kind, REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ) {
        return memory.read_bytes_at(entry.default_data, entry.default_length as usize).unwrap_or_default();
    }
    let mut out = Vec::new();
    loop {
        let text = read_wstr_at(memory, entry.default_data + out.len() as u64);
        out.extend_from_slice(&terminated(&text));
        if kind != REG_MULTI_SZ || text.is_empty() {
            return out;
        }
    }
}

struct Query<'a> {
    ctx: &'a ApiContext,
    context: u64,
    environment: u64,
    /// The buffers the functions were called with.
    made: Vec<u32>,
}

impl Query<'_> {
    /// Hand one value to the entry; the function's status if it failed.
    fn give(&mut self, memory: &mut dyn GuestMemory, entry: &Entry, routine: u64, name: Option<&[u16]>, kind: u32, data: &[u8]) -> Result<(), u32> {
        let named = entry.name != 0 && entry.flags & SUBKEY == 0;
        if entry.flags & DIRECT != 0 {
            let wanted = entry.default_kind >> 24;
            if entry.flags & TYPECHECK != 0 && wanted != kind {
                return Err(STATUS_OBJECT_TYPE_MISMATCH);
            }
        }
        let (ctx, environment) = (self.ctx, self.environment);
        let expand = |text: &[u16]| super::env::expand(&super::env::variables_of(ctx, &mut *memory, environment), text).concat();
        let whole = entry.flags & NOEXPAND != 0 || (entry.flags & DIRECT != 0 && kind == REG_MULTI_SZ);
        let given = if whole { vec![(kind, data.to_vec())] } else { pieces(kind, data, named, expand) };
        for (kind, data) in given {
            if entry.flags & DIRECT != 0 {
                give_direct(ctx, memory, entry.context, kind, &data);
                continue;
            }
            let name_at = name.map_or(0, |name| alloc_wide(ctx, memory, name));
            let data_at = alloc(ctx, data.len());
            let _ = memory.write_bytes(data_at, &data);
            self.made.extend([name_at, data_at]);
            self.call(memory, routine, [name_at.into(), kind.into(), data_at.into(), data.len() as u64], entry)?;
        }
        Ok(())
    }

    fn call(&mut self, memory: &mut dyn GuestMemory, routine: u64, [name, kind, data, length]: [u64; 4], entry: &Entry) -> Result<(), u32> {
        if routine == 0 {
            return Ok(());
        }
        let status = memory.call_guest_at(routine, &[name, kind, data, length, self.context, entry.context]).unwrap_or(0) as u32;
        if (status as i32) < 0 { Err(status) } else { Ok(()) }
    }

    fn values(&self, memory: &mut dyn GuestMemory, key: Key) -> Result<Vec<native::NativeValue>, u32> {
        native::open_key(self.ctx, key.0 as u32, memory.ptr_size() == 4).map(|key| key.values)
    }

    /// All values of `key`.
    fn every(&mut self, memory: &mut dyn GuestMemory, entry: &Entry, routine: u64, key: Key) -> Result<(), u32> {
        for value in self.values(memory, key)? {
            let name: Vec<u16> = value.name.encode_utf16().collect();
            self.give(memory, entry, routine, Some(&name), value.kind, &value.data)?;
            if entry.flags & DELETE != 0 {
                delete_value(self.ctx, memory, key.0, &name);
            }
        }
        Ok(())
    }

    /// The value the entry names, or its default.
    fn one(&mut self, memory: &mut dyn GuestMemory, entry: &Entry, key: Key) -> Result<(), u32> {
        let name = read_wstr_at(memory, entry.name);
        let text = String::from_utf16_lossy(&name);
        let found = self.values(memory, key)?.into_iter().find(|value| otw_fs::filesystem::same_name(&value.name, &text));
        if let Some(value) = found {
            self.give(memory, entry, entry.routine, Some(&name), value.kind, &value.data)?;
            if entry.flags & DELETE != 0 {
                delete_value(self.ctx, memory, key.0, &name);
            }
            return Ok(());
        }
        if entry.flags & REQUIRED != 0 {
            return Err(STATUS_OBJECT_NAME_NOT_FOUND);
        }
        let kind = entry.default_kind & 0xFF_FFFF;
        if kind == 0 {
            return Ok(());
        }
        let data = default_data(memory, entry, kind);
        self.give(memory, entry, entry.routine, Some(&name), kind, &data)
    }

    fn run(&mut self, memory: &mut dyn GuestMemory, top: Key, table: u64) -> Result<(), u32> {
        let size = 7 * u64::from(memory.ptr_size());
        let mut key = top;
        let mut result = Ok(());
        for index in 0.. {
            let entry = entry(memory, table + index * size);
            if entry.routine == 0 && entry.flags & (SUBKEY | DIRECT) == 0 {
                break;
            }
            if entry.flags & (SUBKEY | TOPKEY) != 0 && key.0 != top.0 {
                close(self.ctx, memory, key);
                key = top;
            }
            result = if entry.flags & SUBKEY != 0 {
                let name = String::from_utf16_lossy(&read_wstr_at(memory, entry.name));
                match open_under(self.ctx, memory, top.0, &name, false, KEY_READ) {
                    Ok(sub) => {
                        key = sub;
                        if entry.routine == 0 { Ok(()) } else { self.every(memory, &entry, entry.routine, key) }
                    }
                    Err(STATUS_OBJECT_NAME_NOT_FOUND) if entry.flags & REQUIRED == 0 => Ok(()),
                    Err(status) => Err(status),
                }
            } else if entry.flags & NOVALUE != 0 {
                let text = read_wstr_at(memory, entry.name);
                let name = if entry.name == 0 { 0 } else { alloc_wide(self.ctx, memory, &text) };
                self.made.push(name);
                self.call(memory, entry.routine, [name.into(), 0, 0, 0], &entry)
            } else if entry.name == 0 {
                self.every(memory, &entry, entry.routine, key)
            } else {
                self.one(memory, &entry, key)
            };
            if result.is_err() {
                break;
            }
        }
        if key.0 != top.0 {
            close(self.ctx, memory, key);
        }
        result
    }
}

/// NtRenameKey(key, new name).
fn rename(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u64, name: &[u16]) -> u32 {
    let text = alloc_wide(ctx, memory, name);
    let error = win32(ctx, memory, ADVAPI, "RegRenameKey", &[key, 0, text.into()]) as u32;
    free(ctx, text);
    if error != 5 {
        return status_of_key(error);
    }
    // Refused, or a sibling has the name.
    let sibling = native::open_key(ctx, key as u32, memory.ptr_size() == 4).ok().and_then(|own| {
        let parent = own.name.rsplit_once('\\')?.0.to_owned();
        place(0, &format!("{parent}\\{}", String::from_utf16_lossy(name))).ok()
    });
    if let Some((root, path)) = sibling {
        if let Ok(there) = open_under(ctx, memory, root, &path, false, KEY_READ) {
            close(ctx, memory, there);
            return STATUS_CANNOT_DELETE;
        }
    }
    STATUS_ACCESS_DENIED
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| super::arg(a, i);
    let status = |s: u32| Some(u64::from(s));
    match name {
        "RtlCheckRegistryKey" | "RtlCreateRegistryKey" => {
            let create = name == "RtlCreateRegistryKey";
            match open(ctx, memory, arg(0) as u32, arg(1), create, if create { KEY_ALL_ACCESS } else { KEY_READ }) {
                Ok(key) => {
                    close(ctx, memory, key);
                    status(STATUS_SUCCESS)
                }
                Err(error) => status(error),
            }
        }
        // (relative to, path, name, type, data, its bytes)
        "RtlWriteRegistryValue" => match open(ctx, memory, arg(0) as u32, arg(1), true, KEY_ALL_ACCESS) {
            Ok(key) => {
                let error = win32(ctx, memory, ADVAPI, "RegSetValueExW", &[key.0, arg(2), 0, arg(3), arg(4), arg(5)]) as u32;
                close(ctx, memory, key);
                status(status_of_key(error))
            }
            Err(error) => status(error),
        },
        "RtlDeleteRegistryValue" => match open(ctx, memory, arg(0) as u32, arg(1), false, KEY_ALL_ACCESS) {
            Ok(key) => {
                let value = if arg(2) == 0 { Vec::new() } else { read_wstr_at(memory, arg(2)) };
                let deleted = delete_value(ctx, memory, key.0, &value);
                close(ctx, memory, key);
                status(deleted)
            }
            Err(error) => status(error),
        },
        // (relative to, path, table, context, environment)
        "RtlQueryRegistryValues" | "RtlQueryRegistryValuesEx" => match open(ctx, memory, arg(0) as u32, arg(1), false, KEY_READ) {
            Ok(key) => {
                let mut query = Query { ctx, context: arg(3), environment: arg(4), made: Vec::new() };
                let result = query.run(memory, key, arg(2));
                query.made.into_iter().for_each(|made| free(ctx, made));
                close(ctx, memory, key);
                status(result.err().unwrap_or(STATUS_SUCCESS))
            }
            Err(STATUS_OBJECT_NAME_NOT_FOUND) if arg(0) as u32 & RTL_REGISTRY_OPTIONAL != 0 => status(STATUS_SUCCESS),
            Err(error) => status(error),
        },
        "NtDeleteValueKey" => {
            let value = counted_wide(memory, arg(1));
            status(delete_value(ctx, memory, arg(0), &value))
        }
        "NtRenameKey" => {
            let new = counted_wide(memory, arg(1));
            status(rename(ctx, memory, arg(0), &new))
        }
        "NtFlushKey" => {
            if let Err(error) = native::open_key(ctx, arg(0) as u32, memory.ptr_size() == 4) {
                return status(error);
            }
            status(status_of_key(win32(ctx, memory, ADVAPI, "RegFlushKey", a) as u32))
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
