//! An open key as NTDLL's key calls see it (`ntkey`: NtQueryValueKey,
//! NtEnumerateValueKey, NtQueryKey, NtEnumerateKey, #1955): its native
//! name, its values with their data as Windows NT keeps it (strings in
//! UTF-16), its subkeys, read as the `Reg*` functions read the key (the
//! token's views, the 32-bit view for a 32-bit process).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_KEY_DELETED: u32 = 0xC000_017C;

/// A value: its name and type, its data as Windows NT keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeValue {
    pub name: String,
    pub kind: u32,
    pub data: Vec<u8>,
}

/// An open key: its name under `\REGISTRY`, its values (in the order
/// they were made, as Windows enumerates them), its subkeys' names and
/// when it last changed (a FILETIME).
#[derive(Clone, Debug, PartialEq)]
pub struct NativeKey {
    pub name: String,
    pub values: Vec<NativeValue>,
    pub subkeys: Vec<String>,
    pub written: u64,
}

impl NativeKey {
    /// The value `name`, matched in any case.
    pub fn value(&self, name: &str) -> Option<&NativeValue> {
        self.values.iter().find(|v| same_name(&v.name, name))
    }

    /// The key's own name (its last part).
    pub fn leaf(&self) -> &str {
        self.name.rsplit('\\').next().unwrap_or(&self.name)
    }
}

/// Value data as Windows NT keeps it: OTW's strings (UTF-8, their
/// terminator included) in UTF-16; other data as it is.
fn native_data(kind: u32, data: &[u8]) -> Vec<u8> {
    if !is_string(kind) {
        return data.to_vec();
    }
    String::from_utf8_lossy(data).encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// A key's path (`HKEY_LOCAL_MACHINE\...`, `HKEY_USERS\...`) as its
/// native name, `\REGISTRY\MACHINE\...`, `\REGISTRY\USER\...`.
pub fn native_name(path: &[String]) -> String {
    let mut name = String::from("\\REGISTRY");
    for (at, part) in path.iter().enumerate() {
        name.push('\\');
        match part.as_str() {
            "HKEY_LOCAL_MACHINE" if at == 0 => name.push_str("MACHINE"),
            "HKEY_USERS" if at == 0 => name.push_str("USER"),
            _ => name.push_str(part),
        }
    }
    name
}

/// The open key `handle` (an NTSTATUS for none: a predefined key, as
/// HKEY_CURRENT_USER, is no handle of NTDLL's; a deleted key's
/// STATUS_KEY_DELETED), read as the process's token may (`x86`: a 32-bit
/// process, which reads its view over the 64-bit one).
pub fn open_key(ctx: &ApiContext, handle: u32, x86: bool) -> Result<NativeKey, u32> {
    read_key(ctx, handle, None, x86)
}

/// [`open_key`] of the open key `handle`'s subkey `child`.
pub fn open_subkey(ctx: &ApiContext, handle: u32, child: &str, x86: bool) -> Result<NativeKey, u32> {
    read_key(ctx, handle, Some(child), x86)
}

fn read_key(ctx: &ApiContext, handle: u32, child: Option<&str>, x86: bool) -> Result<NativeKey, u32> {
    if !may_be_key(handle) {
        return Err(STATUS_INVALID_HANDLE);
    }
    let token = crate::win32::security::handles::effective(ctx);
    set_current_user(&token.hkcu());
    let (path, dead) = with(|r| (r.handles.get(&handle).cloned(), r.dead(handle)));
    let mut path = path.ok_or(STATUS_INVALID_HANDLE)?;
    if dead {
        // (Also once a key of its name is made again, #2209.)
        return Err(STATUS_KEY_DELETED);
    }
    let mut named = handle_path(handle).unwrap_or_else(|| path.clone());
    if let Some(child) = child {
        path.push(child.to_owned());
        named.push(child.to_owned());
    }
    if !may_read(&token, &path) {
        return Err(STATUS_ACCESS_DENIED);
    }
    let paths = view_read_paths(&token, &path, x86);
    with(|r| {
        let values = merged_values(&r.root, &paths)?;
        let subkeys = merged_subkeys(&r.root, &paths)?;
        let written = paths.iter().find_map(|p| r.root.find(p)).map_or(0, |k| k.written);
        Some(NativeKey {
            name: native_name(&named),
            values: values.into_iter().map(|v| NativeValue { data: native_data(v.kind, &v.data), name: v.name, kind: v.kind }).collect(),
            subkeys,
            written,
        })
    })
    .ok_or(STATUS_KEY_DELETED)
}

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;
