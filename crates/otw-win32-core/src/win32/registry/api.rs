//! The `Reg*` functions as programs call them: their argument counts, names and data in the caller's text, and the calls themselves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── The API ────────────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    let base = name.strip_suffix('A').or_else(|| name.strip_suffix('W')).unwrap_or(name);
    Some(match base {
        "RegCloseKey" | "RegFlushKey" => 1,
        "RegOpenCurrentUser" => 2,
        "RegDeleteKey" | "RegDeleteValue" | "RegDeleteTree" => 2,
        "RegOpenKey" | "RegCreateKey" | "RegRenameKey" => 3,
        "RegQueryValue" | "RegEnumKey" => 4,
        "RegOpenKeyEx" | "RegSetValue" | "RegNotifyChangeKeyValue" => 5,
        "RegDeleteKeyEx" => 4,
        "RegQueryValueEx" | "RegSetValueEx" | "RegSetKeyValue" => 6,
        "RegEnumKeyEx" | "RegEnumValue" => 8,
        "RegCreateKeyEx" => 9,
        "RegQueryInfoKey" => 12,
        // The non-transacted forms' arguments, then the transaction and
        // a reserved pointer.
        "RegDeleteKeyTransacted" => 6,
        "RegOpenKeyTransacted" => 7,
        "RegCreateKeyTransacted" => 11,
        _ => return None,
    })
}

/// A string argument, whole: UTF-16 for the `W` functions, the code page
/// for the `A` ones (UTF-8 for OTW's own call, #728).
pub(super) fn read_name(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
    } else {
        narrow_text(&read_cstr(memory, va))
    }
}

/// An A function's text as a string: from the code page, or UTF-8 for
/// OTW's own call.
fn narrow_text(bytes: &[u8]) -> String {
    if A_UTF8.with(|u| u.get()) {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        crate::win32::unicode::ansi_to_string(bytes)
    }
}

/// Text as an A function gives it: in the code page (a best fit or '?'
/// for what it lacks, #707), or UTF-8 for OTW's own call.
fn narrow_bytes(text: &str) -> Vec<u8> {
    if A_UTF8.with(|u| u.get()) {
        text.as_bytes().to_vec()
    } else {
        crate::win32::unicode::string_to_cp(text)
    }
}

/// A name as the caller's characters (UTF-16 units, or bytes).
fn name_units(name: &str, wide: bool) -> Vec<u16> {
    if wide {
        name.encode_utf16().collect()
    } else {
        narrow_bytes(name).into_iter().map(u16::from).collect()
    }
}

/// Write a name into a buffer of `capacity` characters (with terminator):
/// its length in the caller's characters, or `None` when it does not fit.
fn write_name(
    memory: &mut dyn GuestMemory,
    va: u32,
    capacity: u32,
    name: &str,
    wide: bool,
) -> Option<u32> {
    let units = name_units(name, wide);
    if units.len() as u32 >= capacity {
        return None;
    }
    let data: Vec<u8> = if wide {
        units.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect()
    } else {
        units.iter().map(|&u| u as u8).chain([0]).collect()
    };
    memory.write_bytes(va, &data)?;
    Some(units.len() as u32)
}

/// Copy value data to a caller's buffer (`size_va` holds its size in bytes
/// and receives the size needed).
fn write_data(
    memory: &mut dyn GuestMemory,
    data: &[u8],
    data_va: u32,
    size_va: u32,
) -> u32 {
    if size_va == 0 {
        return if data_va == 0 { SUCCESS } else { INVALID_PARAMETER };
    }
    let capacity = memory.read_u32(size_va).unwrap_or(0) as usize;
    let _ = memory.write_u32(size_va, data.len() as u32);
    if data_va == 0 {
        return SUCCESS;
    }
    if capacity < data.len() {
        return MORE_DATA;
    }
    let _ = memory.write_bytes(data_va, data);
    SUCCESS
}

/// Value data as a caller sees it: strings (kept in UTF-8) in UTF-16 for
/// `W` functions, in the code page for `A` ones (#728).
fn visible(kind: u32, data: &[u8], wide: bool) -> Vec<u8> {
    if !is_string(kind) {
        return data.to_vec();
    }
    let text = String::from_utf8_lossy(data);
    if wide {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    } else {
        narrow_bytes(&text)
    }
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // RegOpenCurrentUser(access, &key) (#1884): a handle of its own to the
    // user's hive, a new one each time; no access asked ERROR_ACCESS_DENIED,
    // no out pointer ERROR_INVALID_PARAMETER (`api1884.c` `rocu-*`).
    if name == "RegOpenCurrentUser" {
        if args[1] == 0 {
            return Some(ApiOutcome::new(INVALID_PARAMETER, count));
        }
        if args[0] == 0 {
            let _ = memory.write_ptr(args[1], 0);
            return Some(ApiOutcome::new(ACCESS_DENIED, count));
        }
        let opened = dispatch(ctx, memory, "RegOpenKeyExW", &[0x8000_0001, 0, 0, args[0], args[1]])?;
        return Some(ApiOutcome::new(opened.value, count));
    }
    // RegRenameKey has only a Unicode form.
    let wide = name.ends_with('W') || name == "RegRenameKey";
    // An A function's text: in the code page for the program's call,
    // UTF-8 for OTW's own (#728).
    A_UTF8.with(|u| u.set(!wide && crt::paths_utf8(ctx, memory)));
    let base = name.strip_suffix('A').or_else(|| name.strip_suffix('W')).unwrap_or(name);
    let token = crate::win32::security::handles::effective(ctx);
    set_current_user(&token.hkcu());
    // Windows NT's own keys are not there for Windows 95 programs.
    let windows_95 = { let shared = ctx.shared.borrow(); !shared.x64 && !shared.needs_nt };
    WINDOWS_95.with(|w| w.set(windows_95));
    if windows_95 && matches!(base, "RegOpenKey" | "RegOpenKeyEx") {
        if let Some(mut path) = with(|r| r.path(args[0])) {
            path.extend(split(&read_name(memory, args[1], wide)));
            if hidden_from_95(&path) {
                return Some(ApiOutcome::new(2, count)); // ERROR_FILE_NOT_FOUND
            }
        }
    }
    let pid = ctx.shared.borrow().pid;
    // A key its broker opened for a sandboxed process is read (and
    // written, if opened so) through its handle as the broker allowed.
    let token = match granted(args[0]) {
        Some(access) if acts_on_the_key(base, access) => unconfined(&token),
        _ => token,
    };
    MADE.with(|m| m.borrow_mut().take());
    let mut status = call_transacted(memory, &token, pid, base, wide, args);
    // A key made with SECURITY_ATTRIBUTES keeps their DACL, owner and
    // label (#538, #452).
    if let Some(made) = MADE.with(|m| m.borrow_mut().take()) {
        if status == SUCCESS && base == "RegCreateKeyEx" && args[6] != 0 {
            crate::win32::security::api::secure_new_key(ctx, memory, &made, args[6]);
        }
    }
    if status == ACCESS_DENIED && matches!(base, "RegOpenKey" | "RegOpenKeyEx" | "RegCreateKey" | "RegCreateKeyEx") {
        // A sandboxed process: its broker may open it for it.
        if brokered_open(ctx, memory, base, wide, args) {
            status = SUCCESS;
        }
    }
    if std::env::var_os("OTW_TRACE_REGISTRY").is_some() {
        let sub = match base {
            "RegCloseKey" | "RegFlushKey" | "RegEnumKey" | "RegEnumKeyEx" | "RegEnumValue"
            | "RegQueryInfoKey" | "RegNotifyChangeKeyValue" => String::new(),
            _ => read_name(memory, args[1], wide),
        };
        let path = with(|r| r.path(args[0])).map(|p| p.join("\\")).unwrap_or_default();
        eprintln!("[reg] {name} {path} {sub:?} -> {status}");
    }
    Some(ApiOutcome::new(status, count))
}

/// Access rights that change a key (KEY_SET_VALUE, KEY_CREATE_SUB_KEY,
/// DELETE, WRITE_DAC, WRITE_OWNER).
const WRITE_ACCESS: u32 = 0x0002 | 0x0004 | 0x0001_0000 | 0x0004_0000 | 0x0008_0000;

/// The data a value is set to (`size` bytes at `va`), as it is kept:
/// strings whole, in UTF-8, with their terminator (#728).
fn value_data(memory: &mut dyn GuestMemory, kind: u32, va: u32, size: u32, wide: bool) -> Vec<u8> {
    let mut data = memory.read_bytes(va, size as usize).unwrap_or_default();
    if is_string(kind) {
        data = if wide {
            let units: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units).into_bytes()
        } else {
            narrow_text(&data).into_bytes()
        };
        // A string's stored length covers its terminator.
        if data.last() != Some(&0) {
            data.push(0);
        }
    }
    data
}

/// Delete the key at `path` (with everything under it) as `token` may.
fn delete_key_at(token: &Token, path: &[String]) -> u32 {
    let target = match write_target(token, path) {
        Ok(target) => target,
        Err(code) => return code,
    };
    let Some((last, parent)) = target.split_last() else {
        return INVALID_PARAMETER;
    };
    with(|r| {
        let removed = r.root.find_mut(parent).is_some_and(|parent| {
            let before = parent.subkeys.len();
            parent.subkeys.retain(|k| !same_name(&k.name, last));
            parent.subkeys.len() != before
        });
        if removed {
            r.changed(&target);
            key_gone(&target);
            SUCCESS
        } else if target != path && r.root.find(path).is_some() {
            // Only the virtual store's copy is the program's to delete.
            ACCESS_DENIED
        } else {
            NOT_FOUND
        }
    })
}

/// Take everything under the key at `path` and its values away (the key
/// stays), as `token` may.
fn clear_key_at(token: &Token, path: &[String]) -> u32 {
    let target = match write_target(token, path) {
        Ok(target) => target,
        Err(code) => return code,
    };
    with(|r| match r.root.find_mut(&target) {
        Some(key) => {
            let gone: Vec<String> = key.subkeys.iter().map(|k| k.name.clone()).collect();
            key.subkeys.clear();
            key.values.clear();
            r.changed(&target);
            for name in gone {
                key_gone(&[target.clone(), vec![name]].concat());
            }
            SUCCESS
        }
        None => NOT_FOUND,
    })
}

/// Delete one value of the key at `path`, as `token` may.
fn delete_value_at(token: &Token, path: &[String], value: &str) -> u32 {
    let target = match write_target(token, path) {
        Ok(target) => target,
        Err(code) => return code,
    };
    with(|r| {
        let removed = r.root.find_mut(&target).is_some_and(|key| {
            let before = key.values.len();
            key.values.retain(|v| !same_name(&v.name, value));
            key.values.len() != before
        });
        if removed {
            r.changed(&target);
            SUCCESS
        } else if target != path && r.root.find(path).and_then(|k| k.value(value)).is_some() {
            ACCESS_DENIED
        } else {
            NOT_FOUND
        }
    })
}

pub(super) fn call(memory: &mut dyn GuestMemory, token: &Token, name: &str, wide: bool, args: &[u32]) -> u32 {
    let Some(base) = with(|r| r.path(args[0])) else {
        return BAD_HANDLE;
    };
    // A 32-bit process sees the 32-bit view (`wow64_view`); a Windows 95
    // program the one view Windows 95 has.
    let x86 = memory.ptr_size() == 4 && !WINDOWS_95.with(|w| w.get());
    let sub_path = |memory: &mut dyn GuestMemory, va: u32| {
        let mut path = base.clone();
        path.extend(split(&read_name(memory, va, wide).replace('/', "\\")));
        in_view(path, 0, x86)
    };
    match name {
        "RegCloseKey" => with(|r| {
            r.handles.remove(&args[0]);
            brokered_keys().remove(&args[0]);
            r.save_soon();
            SUCCESS
        }),
        "RegFlushKey" => with(|r| {
            r.save();
            SUCCESS
        }),
        "RegNotifyChangeKeyValue" => SUCCESS,
        "RegOpenKey" | "RegOpenKeyEx" | "RegCreateKey" | "RegCreateKeyEx" => {
            // The key in the view the process sees or asks for.
            let access = match name {
                "RegOpenKeyEx" => args[3],
                "RegCreateKeyEx" => args[5],
                _ => 0,
            };
            let mut path = base.clone();
            path.extend(split(&read_name(memory, args[1], wide).replace('/', "\\")));
            let path = in_view(path, access, x86);
            let out = match name {
                "RegOpenKey" | "RegCreateKey" => args[2],
                "RegOpenKeyEx" => args[4],
                _ => args[7],
            };
            if out == 0 {
                return INVALID_PARAMETER;
            }
            let creating = name.starts_with("RegCreate");
            // Opening for writing is a write (Windows refuses it at once),
            // but only a key that is there can be refused: opening a
            // missing one fails as missing.
            let writing = creating || (name == "RegOpenKeyEx" && args[3] & WRITE_ACCESS != 0);
            if writing && !creating && may_read(token, &path) {
                let readable = view_read_paths(token, &path, x86);
                if !with(|r| readable.iter().any(|p| r.root.find(p).is_some())) {
                    let _ = memory.write_ptr(out, 0);
                    return NOT_FOUND;
                }
            }
            let target = if writing {
                match write_target(token, &path) {
                    Ok(target) => Some(target),
                    Err(_) if !creating && access::opens_for_reading_instead(&path) && may_read(token, &path) => None,
                    Err(code) => {
                        let _ = memory.write_ptr(out, 0);
                        return code;
                    }
                }
            } else if may_read(token, &path) {
                None
            } else {
                let _ = memory.write_ptr(out, 0);
                return ACCESS_DENIED;
            };
            let readable = view_read_paths(token, &path, x86);
            let result = with(|r| {
                let exists = readable.iter().any(|p| r.root.find(p).is_some());
                let existed = if creating {
                    let target = target.as_ref().expect("a write");
                    // The key, or its virtual-store copy, made.
                    let made = !r.root.create(target);
                    if made {
                        r.changed(target);
                        key_made(token, target);
                    }
                    exists || !made
                } else if !exists {
                    return None;
                } else {
                    true
                };
                // The handle names the key itself; reads and writes through
                // it find the virtual store again.
                Some((r.open(path), existed))
            });
            match result {
                Some((handle, existed)) => {
                    let _ = memory.write_ptr(out, u64::from(handle));
                    if name == "RegCreateKeyEx" && args[8] != 0 {
                        let _ = memory.write_u32(args[8], if existed { 2 } else { 1 });
                    }
                    SUCCESS
                }
                None => {
                    let _ = memory.write_ptr(out, 0);
                    NOT_FOUND
                }
            }
        }
        "RegDeleteKey" | "RegDeleteKeyEx" => {
            let path = if name == "RegDeleteKeyEx" {
                // RegDeleteKeyEx(key, subkey, view, reserved).
                let mut path = base.clone();
                path.extend(split(&read_name(memory, args[1], wide).replace('/', "\\")));
                in_view(path, args[2], x86)
            } else {
                sub_path(memory, args[1])
            };
            let status = delete_key_at(token, &path);
            // A 32-bit program's key from before the 32-bit view was its
            // own is in the 64-bit view.
            match wow64_fallback(&path) {
                Some(native) if status == NOT_FOUND && x86 => delete_key_at(token, &native),
                _ => status,
            }
        }
        // RegDeleteTree(key, subkey): the subkey with everything under it;
        // without a subkey, everything under the key and its values (the
        // key stays). Firefox's uninstaller's default browser agent.
        "RegDeleteTree" => {
            if args[1] != 0 && !read_name(memory, args[1], wide).is_empty() {
                return call(memory, token, "RegDeleteKey", wide, args);
            }
            let status = clear_key_at(token, &base);
            match wow64_fallback(&base) {
                Some(native) if status == NOT_FOUND && x86 => clear_key_at(token, &native),
                _ => status,
            }
        }
        // RegRenameKey(key, subkey, new name): the key (or its subkey)
        // takes the new name; handles to it and under it follow it.
        // Firefox renames an association key around its UserChoice write.
        "RegRenameKey" => {
            let path = sub_path(memory, args[1]);
            let new_name = read_name(memory, args[2], true);
            if new_name.is_empty() || new_name.contains('\\') {
                return INVALID_PARAMETER;
            }
            let target = match write_target(token, &path) {
                Ok(target) => target,
                Err(code) => return code,
            };
            if target.len() < 3 {
                return INVALID_PARAMETER;
            }
            let (_, parent) = target.split_last().expect("a key under a root");
            with(|r| {
                let Some(parent_key) = r.root.find_mut(parent) else {
                    return NOT_FOUND;
                };
                let last = target.last().expect("a key under a root");
                if !same_name(&last, &new_name) && parent_key.child(&new_name).is_some() {
                    return ACCESS_DENIED;
                }
                let Some(key) = parent_key.child_mut(last) else {
                    return NOT_FOUND;
                };
                key.name = new_name.clone();
                // Handles name keys by path (the key's own, or its
                // virtual-store copy's).
                for prefix in [&path, &target] {
                    for handle_path in r.handles.values_mut() {
                        if handle_path.len() >= prefix.len() && handle_path.iter().zip(prefix.iter()).all(|(a, b)| same_name(&a, b)) {
                            handle_path[prefix.len() - 1] = new_name.clone();
                        }
                    }
                }
                let mut new_path = target.clone();
                *new_path.last_mut().expect("a key") = new_name;
                // What is kept for the key and its subkeys goes with it
                // (#536, #538).
                use crate::win32::security::object_acl;
                if object_acl::any_key_security() {
                    object_acl::moved(&object_acl::key(&target), &object_acl::key(&new_path), true);
                }
                r.changed(&new_path);
                SUCCESS
            })
        }
        "RegDeleteValue" => {
            let value = read_name(memory, args[1], wide);
            let status = delete_value_at(token, &base, &value);
            // A value a 32-bit program set before its view was its own.
            match wow64_fallback(&base) {
                Some(native) if status == NOT_FOUND && x86 => delete_value_at(token, &native, &value),
                _ => status,
            }
        }
        "RegSetValue" => {
            // RegSetValue(key, subkey, REG_SZ, data, length): a subkey's default.
            let path = sub_path(memory, args[1]);
            let target = match write_target(token, &path) {
                Ok(target) => target,
                Err(code) => return code,
            };
            let text = read_name(memory, args[3], wide);
            with(|r| {
                r.root.create(&target);
                r.root.find_mut(&target).expect("created").set_value("", REG_SZ, sz(text.as_bytes()));
                r.changed(&target);
                SUCCESS
            })
        }
        // RegSetKeyValue(key, subkey, value, type, data, size): the subkey
        // (made if need be) gets the value, as RegCreateKeyEx and
        // RegSetValueEx would do (Firefox's default browser agent).
        "RegSetKeyValue" => {
            let path = sub_path(memory, args[1]);
            let value = read_name(memory, args[2], wide);
            let target = match write_target(token, &path) {
                Ok(target) => target,
                Err(code) => return code,
            };
            let kind = args[3];
            let data = value_data(memory, kind, args[4], args[5], wide);
            with(|r| {
                r.root.create(&target);
                r.root.find_mut(&target).expect("created").set_value(&value, kind, data);
                r.changed(&target);
                SUCCESS
            })
        }
        "RegSetValueEx" => {
            let value = read_name(memory, args[1], wide);
            let target = match write_target(token, &base) {
                Ok(target) => target,
                Err(code) => return code,
            };
            let kind = args[3];
            let data = value_data(memory, kind, args[4], args[5], wide);
            // A 32-bit program's key that is only in the 64-bit view (from
            // before its own view): the write makes its view's.
            let fallback = if x86 { wow64_fallback(&base) } else { None };
            with(|r| {
                if r.root.find(&base).is_none() && r.root.find(&target).is_none() && !fallback.as_ref().is_some_and(|native| r.root.find(native).is_some()) {
                    return BAD_HANDLE;
                }
                // The first write of a virtualized key makes its copy.
                r.root.create(&target);
                r.root.find_mut(&target).expect("created").set_value(&value, kind, data);
                r.changed(&target);
                SUCCESS
            })
        }
        "RegQueryValue" => {
            // RegQueryValue(key, subkey, data, &size): a subkey's default, ""
            // when it has none.
            let path = sub_path(memory, args[1]);
            if !may_read(token, &path) {
                return ACCESS_DENIED;
            }
            let paths = view_read_paths(token, &path, x86);
            let Some(data) = with(|r| {
                let keys: Vec<&Key> = paths.iter().filter_map(|p| r.root.find(p)).collect();
                if keys.is_empty() {
                    return None;
                }
                Some(match keys.iter().find_map(|k| k.value("")) {
                    Some(value) if is_string(value.kind) => value.data.clone(),
                    _ => vec![0],
                })
            }) else {
                return NOT_FOUND;
            };
            write_data(memory, &visible(REG_SZ, &data, wide), args[2], args[3])
        }
        "RegQueryValueEx" => {
            let value = read_name(memory, args[1], wide);
            if !may_read(token, &base) {
                return ACCESS_DENIED;
            }
            let paths = view_read_paths(token, &base, x86);
            let Some((kind, data)) = with(|r| {
                let found = paths.iter().filter_map(|p| r.root.find(p)).find_map(|k| k.value(&value))?;
                Some((found.kind, found.data.clone()))
            }) else {
                return NOT_FOUND;
            };
            if args[3] != 0 {
                let _ = memory.write_u32(args[3], kind);
            }
            write_data(memory, &visible(kind, &data, wide), args[4], args[5])
        }
        "RegEnumKey" | "RegEnumKeyEx" => {
            if !may_read(token, &base) {
                return ACCESS_DENIED;
            }
            let paths = view_read_paths(token, &base, x86);
            let Some(child) = with(|r| merged_subkeys(&r.root, &paths).and_then(|names| names.get(args[1] as usize).cloned())) else {
                return NO_MORE_ITEMS;
            };
            if name == "RegEnumKey" {
                return if write_name(memory, args[2], args[3], &child, wide).is_some() {
                    SUCCESS
                } else {
                    MORE_DATA
                };
            }
            let capacity = memory.read_u32(args[3]).unwrap_or(0);
            let Some(length) = write_name(memory, args[2], capacity, &child, wide) else {
                return MORE_DATA;
            };
            let _ = memory.write_u32(args[3], length);
            if args[5] != 0 && args[6] != 0 {
                let capacity = memory.read_u32(args[6]).unwrap_or(0);
                let _ = write_name(memory, args[5], capacity, "", wide);
                let _ = memory.write_u32(args[6], 0);
            }
            if args[7] != 0 {
                let _ = memory.write_bytes(args[7], &[0; 8]);
            }
            SUCCESS
        }
        "RegEnumValue" => {
            // (key, index, name, &name_len, reserved, &type, data, &data_size)
            if !may_read(token, &base) {
                return ACCESS_DENIED;
            }
            let paths = view_read_paths(token, &base, x86);
            let Some(value) = with(|r| merged_values(&r.root, &paths).and_then(|values| values.get(args[1] as usize).cloned())) else {
                return NO_MORE_ITEMS;
            };
            let capacity = memory.read_u32(args[3]).unwrap_or(0);
            let Some(length) = write_name(memory, args[2], capacity, &value.name, wide) else {
                return MORE_DATA;
            };
            let _ = memory.write_u32(args[3], length);
            if args[5] != 0 {
                let _ = memory.write_u32(args[5], value.kind);
            }
            write_data(memory, &visible(value.kind, &value.data, wide), args[6], args[7])
        }
        "RegQueryInfoKey" => {
            // (key, class, &class_len, reserved, &subkeys, &max_subkey_len,
            //  &max_class_len, &values, &max_value_name_len, &max_value_len,
            //  &security_descriptor_size, &last_write_time)
            if !may_read(token, &base) {
                return ACCESS_DENIED;
            }
            let paths = view_read_paths(token, &base, x86);
            let Some(info) = with(|r| {
                let subkeys = merged_subkeys(&r.root, &paths)?;
                let values = merged_values(&r.root, &paths)?;
                // (In the caller's characters and bytes, #728.)
                Some([
                    subkeys.len() as u32,
                    subkeys.iter().map(|k| name_units(k, wide).len() as u32).max().unwrap_or(0),
                    0,
                    values.len() as u32,
                    values.iter().map(|v| name_units(&v.name, wide).len() as u32).max().unwrap_or(0),
                    values.iter().map(|v| visible(v.kind, &v.data, wide).len() as u32).max().unwrap_or(0),
                    0,
                ])
            }) else {
                return BAD_HANDLE;
            };
            if args[1] != 0 && args[2] != 0 {
                let capacity = memory.read_u32(args[2]).unwrap_or(0);
                let _ = write_name(memory, args[1], capacity, "", wide);
                let _ = memory.write_u32(args[2], 0);
            }
            for (index, value) in (4..11).zip(info) {
                if args[index] != 0 {
                    let _ = memory.write_u32(args[index], value);
                }
            }
            if args[11] != 0 {
                let written = with(|r| paths.iter().find_map(|p| r.root.find(p)).map_or(0, |k| k.written));
                let _ = memory.write_bytes(args[11], &written.to_le_bytes());
            }
            SUCCESS
        }
        _ => NOT_FOUND,
    }
}
