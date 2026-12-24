//! Keys a sandboxed process may open: those its broker granted it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A registry function of process `pid`, in the transaction it names
/// (`Reg*Transacted`) or its key was opened in, if any: what it reads
/// and changes is the transaction's view of the tree, and the keys it
/// opens are in the transaction too.
/// Keys a sandboxed process's broker opened for it, with the access the
/// process asked for: the broker checked the access when it opened the
/// key, and the handle keeps it (Windows checks a key's access when it
/// is opened, not at each use).
pub(super) fn brokered_keys() -> std::sync::MutexGuard<'static, HashMap<u32, u32>> {
    static KEYS: std::sync::OnceLock<std::sync::Mutex<HashMap<u32, u32>>> = std::sync::OnceLock::new();
    KEYS.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The access a sandbox's broker opened `handle` with for its process.
pub fn granted(handle: u32) -> Option<u32> {
    if !may_be_key(handle) {
        return None;
    }
    brokered_keys().get(&handle).copied()
}

/// Note that the broker opened `handle` with `access` for its process.
pub fn grant(handle: u32, access: u32) {
    brokered_keys().insert(handle, access);
}

/// KEY_SET_VALUE, or MAXIMUM_ALLOWED / GENERIC_ALL / GENERIC_WRITE: the
/// key's values may be changed through the handle.
const SET_VALUE_ACCESS: u32 = 0x0002 | 0x0200_0000 | 0x1000_0000 | 0x4000_0000;

/// Whether `base` reads or writes the key `handle` names itself (not a
/// subkey of it, which is checked as it is opened), and `access` allows
/// it.
pub(super) fn acts_on_the_key(base: &str, access: u32) -> bool {
    match base {
        "RegQueryValueEx" | "RegEnumKey" | "RegEnumKeyEx" | "RegEnumValue" | "RegQueryInfoKey" | "RegNotifyChangeKeyValue" => true,
        "RegSetValueEx" | "RegDeleteValue" => access & SET_VALUE_ACCESS != 0,
        _ => false,
    }
}

/// The token without what a sandbox took away: what its broker's
/// handles are used as.
pub(super) fn unconfined(token: &Token) -> Token {
    let mut token = token.clone();
    token.limits = Default::default();
    token
}

/// A key's native name (`HKEY_LOCAL_MACHINE\X` is `\REGISTRY\MACHINE\X`,
/// `HKEY_USERS\X` `\REGISTRY\USER\X`, `HKEY_CLASSES_ROOT\X` the
/// machine's classes' X), as ADVAPI32 hands it to NtOpenKey.
pub fn native_key_name(path: &[String]) -> Option<String> {
    let (root, rest) = path.split_first()?;
    let mut native = match root.to_ascii_uppercase().as_str() {
        "HKEY_LOCAL_MACHINE" => String::from("\\REGISTRY\\MACHINE"),
        "HKEY_USERS" => String::from("\\REGISTRY\\USER"),
        "HKEY_CLASSES_ROOT" => String::from("\\REGISTRY\\MACHINE\\SOFTWARE\\Classes"),
        _ => return None,
    };
    for part in rest {
        native.push('\\');
        native.push_str(part);
    }
    Some(native)
}

/// RegOpenKey(Ex) or RegCreateKey(Ex) its token refused, in a sandboxed
/// process whose broker intercepts NtOpenKey(Ex)/NtCreateKey: asked of
/// the broker, as Windows' ADVAPI32 would through NTDLL. Whether the
/// broker opened it (the handle written where the call asked).
pub(super) fn brokered_open(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: &str, wide: bool, (args, whole): (&[u32], &[u64])) -> bool {
    // (The name and the outs whole, #1962.)
    let w = |index: usize| whole_at(args, whole, index);
    let Some(mut path) = with(|r| r.path(args[0])) else {
        return false;
    };
    path.extend(split(&read_name(memory, w(1), wide).replace('/', "\\")));
    let Some(native) = native_key_name(&path) else {
        return false;
    };
    // MAXIMUM_ALLOWED for the old forms.
    let (access, out, create) = match base {
        "RegOpenKey" => (0x0200_0000, w(2), None),
        "RegCreateKey" => (0x0200_0000, w(2), Some(0)),
        "RegOpenKeyEx" => (args[3], w(4), None),
        _ => (args[5], w(7), Some(args[4])),
    };
    let Some((handle, disposition)) = crate::win32::ntfile::brokered_key(ctx, memory, &native, access, create) else {
        return false;
    };
    grant(handle, access);
    let _ = memory.write_ptr_at(out, u64::from(handle));
    if base == "RegCreateKeyEx" && w(8) != 0 {
        let _ = memory.write_u32_at(w(8), if disposition == 0 { 2 } else { disposition });
    }
    true
}
