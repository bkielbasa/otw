//! The W functions that are not an A function wrapped: implemented here in UTF-16.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Native W functions ──────────────────────────────────────────────────

/// LOGFONTA is 60 bytes (32-byte face name); LOGFONTW is 92 (32 WCHARs).
pub(super) fn logfont_w_to_a(wide: &[u8]) -> Vec<u8> {
    let mut out = wide[..28].to_vec();
    let face: Vec<u16> = wide[28..92].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let mut face = wide_to_ansi(&face);
    face.resize(32, 0);
    out.extend_from_slice(&face);
    out
}

pub(super) fn logfont_a_to_w(ansi: &[u8]) -> Vec<u8> {
    let mut out = ansi[..28].to_vec();
    for &byte in &ansi[28..60] {
        out.extend_from_slice(&(byte as u16).to_le_bytes());
    }
    out
}

fn string_type(unit: u16) -> u16 {
    // CT_CTYPE1 flags for Latin-1.
    let ch = char::from_u32(unit as u32).unwrap_or('\0');
    let mut flags = 0u16;
    if ch.is_uppercase() {
        flags |= 0x1;
    }
    if ch.is_lowercase() {
        flags |= 0x2;
    }
    if ch.is_ascii_digit() {
        flags |= 0x4;
    }
    if ch.is_whitespace() {
        flags |= 0x8;
    }
    if ch.is_ascii_punctuation() {
        flags |= 0x10;
    }
    if ch.is_control() {
        flags |= 0x20;
    }
    if ch == ' ' || ch == '\t' {
        flags |= 0x40;
    }
    if ch.is_ascii_hexdigit() {
        flags |= 0x80;
    }
    if ch.is_alphabetic() {
        flags |= 0x100;
    }
    flags
}

pub fn case_map(unit: u16, upper: bool) -> u16 {
    let Some(ch) = char::from_u32(unit as u32) else {
        return unit;
    };
    let mapped = if upper { ch.to_uppercase().next() } else { ch.to_lowercase().next() };
    mapped.map(|c| c as u32).filter(|&c| c < 0x10000).unwrap_or(unit as u32) as u16
}

pub const LCMAP_LOWERCASE: u32 = 0x100;
pub const LCMAP_UPPERCASE: u32 = 0x200;
pub const LCMAP_LINGUISTIC_CASING: u32 = 0x0100_0000;

/// LCMapString's case of `unit` (coll1650's map lines, #1650): as
/// `case_map`, but without LCMAP_LINGUISTIC_CASING "ı" has no capital and
/// "İ" no small letter; with it in Turkish "i" is "İ"'s small letter and
/// "ı" "I"'s.
pub fn lcmap_case(unit: u16, upper: bool, linguistic: bool, turkish: bool) -> u16 {
    match (unit, upper) {
        (0x69, true) if linguistic && turkish => 0x130,
        (0x131, true) if linguistic => 0x49,
        (0x131, true) => 0x131,
        (0x49, false) if linguistic && turkish => 0x131,
        (0x130, false) if linguistic => 0x69,
        (0x130, false) => 0x130,
        _ => case_map(unit, upper),
    }
}

/// The text LCMapString(LCMAP_UPPERCASE or LCMAP_LOWERCASE) gives in the
/// locale `lcid` with `flags`.
fn lcmap_text(text: Vec<u16>, lcid: u32, flags: u32) -> Vec<u16> {
    if flags & (LCMAP_UPPERCASE | LCMAP_LOWERCASE) == 0 {
        return text;
    }
    let upper = flags & LCMAP_UPPERCASE != 0;
    let linguistic = flags & LCMAP_LINGUISTIC_CASING != 0;
    let turkish = collate::tailor::of_lcid(lcid).is_some_and(|t| t.turkish);
    text.into_iter().map(|u| lcmap_case(u, upper, linguistic, turkish)).collect()
}

pub(super) const ERROR_INVALID_FLAGS: u32 = 1004;
pub(super) const ERROR_INVALID_PARAMETER: u32 = 87;
pub(super) const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
pub const LCMAP_SORTKEY: u32 = 0x400;

/// CompareStringEx: CSTR_LESS_THAN (1), CSTR_EQUAL (2) or
/// CSTR_GREATER_THAN (3) in Windows' linguistic order with `flags`; 0 with
/// ERROR_INVALID_FLAGS or ERROR_INVALID_PARAMETER (a NULL string) (#700),
/// in the order of the locale `lcid` (#1650).
pub fn compare_string(ctx: &ApiContext, lcid: u32, flags: u32, a: Option<&[u16]>, b: Option<&[u16]>) -> u32 {
    if flags & !collate::nls::COMPARE_FLAGS != 0 {
        set_last_error(ctx, ERROR_INVALID_FLAGS);
        return 0;
    }
    let (Some(a), Some(b)) = (a, b) else {
        set_last_error(ctx, ERROR_INVALID_PARAMETER);
        return 0;
    };
    (collate::nls::compare_in(a, b, flags, collate::tailor::of_lcid(lcid)) as i32 + 2) as u32
}

/// lstrcmp(i)W/A: -1, 0 or 1 as CompareString with `flags`; a NULL
/// string is before every other one, and two are equal. The strings'
/// addresses as the caller has them (whole for a 64-bit program's, whose
/// may be above 4 GiB with a low half of 0, #2028).
pub fn lstrcmp<A: Copy + Into<u64>>(a: A, b: A, mut read: impl FnMut(A) -> Vec<u16>, flags: u32) -> u32 {
    match (a.into(), b.into()) {
        (0, 0) => 0,
        (0, _) => u32::MAX,
        (_, 0) => 1,
        _ => {
            let (a, b) = (read(a), read(b));
            collate::nls::compare(&a, &b, flags) as i32 as u32
        }
    }
}

/// LCMapString(LCMAP_SORTKEY) of `text` into `buffer` (`capacity` bytes):
/// the key's length in bytes with its last 0, or that needed when
/// `capacity` is 0; 0 and ERROR_INSUFFICIENT_BUFFER when it does not fit.
/// The key is the locale `lcid`'s (#1650).
pub fn give_sort_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, lcid: u32, text: &[u16], flags: u32, buffer: u64, capacity: u32) -> u32 {
    let flags = flags & collate::nls::COMPARE_FLAGS;
    let key = collate::nls::sort_key_in(text, flags, collate::tailor::of_lcid(lcid));
    let bytes = key.bytes();
    if capacity == 0 {
        return bytes.len() as u32;
    }
    if (capacity as usize) < bytes.len() {
        set_last_error(ctx, ERROR_INSUFFICIENT_BUFFER);
        return 0;
    }
    let _ = memory.write_bytes_at(buffer, bytes);
    bytes.len() as u32
}

/// A counted UTF-16 argument (`-1` = NUL-terminated).
/// `va` whole (#1919).
fn counted(memory: &mut dyn GuestMemory, va: u64, count: u32) -> Vec<u16> {
    if count as i32 >= 0 {
        read_wide_n_at(memory, va, count as usize)
    } else {
        read_wstr_at(memory, va)
    }
}

/// A string allocated once per process and kept (GetCommandLineW etc.).
fn cached_wide(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: &str, units: impl FnOnce(&mut dyn GuestMemory) -> Vec<u16>) -> u32 {
    if let Some(&va) = ctx.shared.borrow().wide_strings.get(key) {
        return va;
    }
    let units = units(memory);
    let va = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 4).unwrap_or(0);
    write_wide(memory, va, &units, true);
    let _ = memory.write_bytes(va + units.len() as u32 * 2, &[0, 0, 0, 0]);
    ctx.shared.borrow_mut().wide_strings.insert(key.to_string(), va);
    va
}

pub(super) fn native(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &str,
    args: &[u32],
    count: usize,
    caller: u32,
) -> Option<ApiOutcome> {
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let mut temps = Temps::default();
    // A pointer argument whole: a 64-bit program's buffers may be above
    // 4 GiB, with no low mirror (#1919).
    let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    let value = match name {
        // ── KERNEL32 ──
        // CompareStringW's order in the user's locale (lstrcmpiW without
        // case): -1, 0, 1; NULL before any string (#700).
        "lstrcmpW" | "lstrcmpiW" => {
            let flags = if name == "lstrcmpiW" { collate::nls::NORM_IGNORECASE } else { 0 };
            lstrcmp(w(0), w(1), |va| read_wstr_at(memory, va), flags)
        }
        // (The strings whole, #2028; the result, the destination, comes
        // back whole through `x64::derived`.)
        "lstrcpyW" => {
            let text = read_wstr_at(memory, w(1));
            write_wide_at(memory, w(0), &text, true);
            args[0]
        }
        "lstrcpynW" => {
            let text = read_wstr_at(memory, w(1));
            let max = (args[2] as usize).saturating_sub(1);
            write_wide_at(memory, w(0), &text[..text.len().min(max)], true);
            args[0]
        }
        "lstrcatW" => {
            let mut text = read_wstr_at(memory, w(0));
            text.extend(read_wstr_at(memory, w(1)));
            write_wide_at(memory, w(0), &text, true);
            args[0]
        }
        // (path, &high): the size the file takes, which is its size here.
        "GetCompressedFileSizeW" => {
            let path = crate::win32::crt::wide_path(&read_wstr_at(memory, w(0)));
            match crate::win32::crt::host_path_in(ctx, &path).and_then(|host| std::fs::metadata(host).ok()) {
                Some(metadata) if metadata.is_file() => {
                    let size = metadata.len();
                    if w(1) != 0 {
                        let _ = memory.write_u32_at(w(1), (size >> 32) as u32);
                    }
                    size as u32
                }
                _ => {
                    set_last_error(ctx, 2); // ERROR_FILE_NOT_FOUND
                    u32::MAX // INVALID_FILE_SIZE
                }
            }
        }
        // (process, class): kept for GetPriorityClass (#1853).
        "SetPriorityClass" => {
            crate::win32::procs::priority::set(ctx, args[0], args[1]);
            1
        }
        // Folder change notifications (#1831).
        "FindNextChangeNotification" | "FindCloseChangeNotification" => return crate::win32::dirwatch::dispatch(ctx, memory, name, args),
        // (buffer length in characters, buffer): "C:\\", "D:\\" when
        // there is one, then an empty string; the length without the last
        // zero, or what is needed when the buffer is too small.
        "GetLogicalDriveStringsW" => {
            let units: Vec<u16> = crate::win32::crt::drive_strings().into_iter().map(u16::from).collect();
            if args[0] as usize >= units.len() {
                let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                let _ = memory.write_bytes_at(w(1), &bytes);
                (units.len() - 1) as u32
            } else {
                units.len() as u32
            }
        }
        // The line whole, not its code-page form (#726).
        "GetCommandLineW" => cached_wide(ctx, memory, "command line", |memory| crate::win32::command_line_wide(ctx, memory)),
        "GetEnvironmentStringsW" => {
            let mut units: Vec<u16> = Vec::new();
            for entry in crate::win32::env::block(ctx) {
                units.extend(entry.encode_utf16());
                units.push(0);
            }
            units.push(0);
            let va = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 2).unwrap_or(0);
            write_wide(memory, va, &units, true);
            va
        }
        "FreeEnvironmentStringsW" => {
            // (A block above 4 GiB is no block of OTW's heap, #2028.)
            if let Ok(block) = u32::try_from(w(0)) {
                ctx.shared.borrow_mut().heap.free(block);
            }
            1
        }
        "GetEnvironmentVariableW" | "GetEnvironmentVariableA" => {
            // (name, buffer, size in characters)
            // An A caller's name in the code page and its value there, a
            // character it lacks as its best fit (#783); OTW's own call in
            // UTF-8 (`crt::text_in`, `crt::path_out`).
            let wide = name.ends_with('W');
            let key = if wide { String::from_utf16_lossy(&read_wstr_at(memory, w(0))) } else { {
                let bytes = crate::win32::read_cstr_at(memory, w(0));
                crate::win32::crt::text_in(ctx, memory, &bytes)
            } };
            match crate::win32::env::get(ctx, &key) {
                Some(value) => {
                    let units: Vec<u16> = value.encode_utf16().collect();
                    let bytes = if wide { Vec::new() } else { crate::win32::crt::path_out(ctx, memory, value.as_bytes()) };
                    let length = if wide { units.len() } else { bytes.len() } as u32;
                    if w(1) == 0 || args[2] <= length {
                        length + 1
                    } else {
                        if wide {
                            write_wide_at(memory, w(1), &units, true);
                        } else {
                            let mut bytes = bytes;
                            bytes.push(0);
                            let _ = memory.write_bytes_at(w(1), &bytes);
                        }
                        set_last_error(ctx, 0);
                        length
                    }
                }
                None => {
                    set_last_error(ctx, 203); // ERROR_ENVVAR_NOT_FOUND
                    0
                }
            }
        }
        "SetEnvironmentVariableW" | "SetEnvironmentVariableA" => {
            // (An A caller's name and value in the code page, #783.)
            let wide = name.ends_with('W');
            let read = |memory: &mut dyn GuestMemory, va: u64| {
                if wide {
                    String::from_utf16_lossy(&read_wstr_at(memory, va))
                } else {
                    let bytes = crate::win32::read_cstr_at(memory, va);
                    crate::win32::crt::text_in(ctx, memory, &bytes)
                }
            };
            let key = read(memory, w(0));
            let value = (w(1) != 0).then(|| read(memory, w(1)));
            crate::win32::env::set(ctx, &key, value.as_deref());
            // ProcessParameters' environment block is a new one (#1999).
            crate::win32::procparams::environment_changed(ctx, memory);
            1
        }
        "GetStartupInfoW" => {
            crate::win32::sync::write_startup_info(ctx, memory, w(0), true);
            0
        }
        "GetVersionExW" | "GetVersionExA" => {
            // OSVERSIONINFO: Windows 95 (4.0.950), or for programs that
            // need NT and 64-bit ones Windows 10 if their manifest says
            // they support it, else 8.1 or 8 (`compat_version`).
            write_version_info(memory, w(0), &compat_version(ctx), name == "GetVersionExW");
            1
        }
        // (locale, flags, string, count, string, count): Windows'
        // linguistic order (win32::collate::nls), CSTR_LESS_THAN (1),
        // CSTR_EQUAL or CSTR_GREATER_THAN; 0 with the last error for flags
        // it does not take or a NULL string (#700).
        "CompareStringW" => {
            let text = |memory: &mut dyn GuestMemory, va: u64, count: u32| (va != 0).then(|| counted(memory, va, count));
            let (a, b) = (text(memory, w(2), args[3]), text(memory, w(4), args[5]));
            compare_string(ctx, args[0], args[1], a.as_deref(), b.as_deref())
        }
        // LCMAP_SORTKEY: the key's bytes (their count, the last one 0;
        // the count needed for a capacity of 0) (#700).
        "LCMapStringW" if args[1] & LCMAP_SORTKEY != 0 => {
            let text = counted(memory, w(2), args[3]);
            give_sort_key(ctx, memory, args[0], &text, args[1], w(4), args[5])
        }
        "LCMapStringW" => {
            let mut text = counted(memory, w(2), args[3]);
            if args[3] as i32 == -1 {
                text.push(0);
            }
            text = lcmap_text(text, args[0], args[1]);
            if args[5] == 0 {
                text.len() as u32
            } else if (text.len() as u32) > args[5] {
                set_last_error(ctx, 122);
                0
            } else {
                write_wide_at(memory, w(4), &text, false);
                text.len() as u32
            }
        }
        "CompareStringA" | "LCMapStringA" | "GetStringTypeA" => {
            // The ANSI forms over the wide implementations (Latin-1).
            let narrow = |memory: &mut dyn GuestMemory, va: u64, count: u32| -> Vec<u16> {
                let bytes = if count as i32 == -1 {
                    crate::win32::read_cstr_at(memory, va)
                } else {
                    memory.read_bytes_at(va, count as usize).unwrap_or_default()
                };
                ansi_to_wide(&bytes)
            };
            match name {
                // As CompareStringW, on the texts in the ANSI code page; a
                // NUL in a counted one counts for nothing, as in the wide
                // one. SORT_DIGITSASNUMBERS is the W function's only.
                "CompareStringA" => {
                    if args[1] & collate::nls::SORT_DIGITSASNUMBERS != 0 {
                        set_last_error(ctx, ERROR_INVALID_FLAGS);
                        return ok(0);
                    }
                    let a = (w(2) != 0).then(|| narrow(memory, w(2), args[3]));
                    let b = (w(4) != 0).then(|| narrow(memory, w(4), args[5]));
                    compare_string(ctx, args[0], args[1], a.as_deref(), b.as_deref())
                }
                "LCMapStringA" if args[1] & LCMAP_SORTKEY != 0 => {
                    let text = narrow(memory, w(2), args[3]);
                    give_sort_key(ctx, memory, args[0], &text, args[1], w(4), args[5])
                }
                "LCMapStringA" => {
                    let mut text = narrow(memory, w(2), args[3]);
                    if args[3] as i32 == -1 {
                        text.push(0);
                    }
                    text = lcmap_text(text, args[0], args[1]);
                    let bytes = wide_to_ansi(&text);
                    if args[5] == 0 {
                        bytes.len() as u32
                    } else if bytes.len() as u32 > args[5] {
                        set_last_error(ctx, 122);
                        0
                    } else {
                        let _ = memory.write_bytes_at(w(4), &bytes);
                        bytes.len() as u32
                    }
                }
                _ => {
                    // GetStringTypeA(locale, info type, text, count, types)
                    let text = narrow(memory, w(2), args[3]);
                    let flags: Vec<u8> = text.iter().flat_map(|&u| string_type(u).to_le_bytes()).collect();
                    let _ = memory.write_bytes_at(w(4), &flags);
                    1
                }
            }
        }
        "GetStringTypeW" => {
            let text = counted(memory, w(1), args[2]);
            let flags: Vec<u8> = text.iter().flat_map(|&u| string_type(u).to_le_bytes()).collect();
            let _ = memory.write_bytes_at(w(3), &flags);
            1
        }
        "FormatMessageW" => crate::win32::misc::format_message(ctx, memory, args, true),
        "WinExec" => 33,
        // Paths given back whole, their lengths in UTF-16 units (#706).
        "GetFullPathNameW" => {
            let path = path_arg_at(ctx, memory, &mut temps, w(0));
            let (value, full) = a_path_out(ctx, memory, dll, "GetFullPathNameA", &[u64::from(path), 0, 0, 0], 2, Some(1), caller);
            if value == 0 {
                0
            } else {
                let result = give_path(memory, w(2), args[1], &full);
                if w(3) != 0 && result < args[1] {
                    // lpFilePart: the last path component, a pointer of
                    // the process's width.
                    let start = full.iter().rposition(|&u| u == b'\\' as u16).map(|i| i + 1).unwrap_or(0);
                    let _ = memory.write_ptr_at(w(3), w(2) + start as u64 * 2);
                }
                result
            }
        }
        "GetCurrentDirectoryW" | "GetTempPathW" => {
            let a_name = if name == "GetCurrentDirectoryW" { "GetCurrentDirectoryA" } else { "GetTempPathA" };
            let (value, path) = a_path_out(ctx, memory, dll, a_name, &[0, 0], 1, Some(0), caller);
            if value == 0 { 0 } else { give_path(memory, w(1), args[0], &path) }
        }
        "GetModuleFileNameW" => {
            let (value, path) = a_path_out(ctx, memory, dll, "GetModuleFileNameA", &[w(0), 0, 0], 1, Some(2), caller);
            if value == 0 {
                0
            } else if args[2] == 0 {
                set_last_error(ctx, 122); // ERROR_INSUFFICIENT_BUFFER
                0
            } else if (path.len() as u32) < args[2] {
                write_wide_at(memory, w(1), &path, true);
                path.len() as u32
            } else {
                // Cut to the buffer, with its NUL, as Windows XP and later.
                write_wide_at(memory, w(1), &path[..args[2] as usize - 1], true);
                set_last_error(ctx, 122);
                args[2]
            }
        }
        // (directory, prefix, unique, buffer of MAX_PATH characters)
        "GetTempFileNameW" => {
            let (directory, prefix) = (path_arg_at(ctx, memory, &mut temps, w(0)), path_arg_at(ctx, memory, &mut temps, w(1)));
            let (value, path) = a_path_out(ctx, memory, dll, "GetTempFileNameA", &[u64::from(directory), u64::from(prefix), u64::from(args[2]), 0], 3, None, caller);
            if value != 0 && w(3) != 0 {
                write_wide_at(memory, w(3), &path[..path.len().min(259)], true);
            }
            value
        }
        "FindResourceExW" => {
            // FindResourceExW(module, type, name, language) -> FindResourceA(module, name, type)
            let kind = ansi_arg_at(ctx, memory, &mut temps, w(1));
            let resource = ansi_arg_at(ctx, memory, &mut temps, w(2));
            call_a(ctx, memory, dll, "FindResourceA", &[args[0], resource, kind], caller) // guard: values (a module handle, OTW's copies)
        }
        "FindFirstFileW" | "FindNextFileW" => {
            // WIN32_FIND_DATAA (320 bytes) to WIN32_FIND_DATAW (592 bytes),
            // the name as the search found it (UTF-8), whole (#706).
            let data = temps.zeroed(ctx, memory, 320);
            let (a_name, first) = if name == "FindFirstFileW" {
                ("FindFirstFileA", path_arg_at(ctx, memory, &mut temps, w(0)))
            } else {
                ("FindNextFileA", args[0])
            };
            let result = call_a(ctx, memory, dll, a_name, &[first, data], caller);
            if result != 0 && result != u32::MAX {
                let handle = if name == "FindFirstFileW" { result } else { args[0] };
                let found = {
                    let shared = ctx.shared.borrow();
                    shared.finds.get(&handle).and_then(|search| search.entries.get(search.next.checked_sub(1)?)).map(|(entry, _)| entry.clone())
                };
                let ansi = memory.read_bytes(data, 320).unwrap_or_else(|| vec![0; 320]);
                // A search of a share: the name as the server gave it.
                let found = found.or_else(|| crate::win32::netfs::found_name(ctx, handle).map(String::into_bytes));
                let units = match found {
                    Some(entry) => crate::win32::crt::path_wide(&entry),
                    None => ansi_to_wide(&ansi[44..44 + ansi[44..304].iter().position(|&b| b == 0).unwrap_or(260)]),
                };
                // cAlternateFileName: the 8.3 name (ASCII), if any.
                let short: Vec<u16> = ansi[304..318].iter().take_while(|&&b| b != 0).map(|&b| u16::from(b)).collect();
                let _ = memory.write_bytes_at(w(1), &find_data_wide(&ansi[..44], &units, &short));
            }
            result
        }
        "GetFileAttributesExW" => {
            let path = crate::win32::crt::wide_path(&read_wstr_at(memory, w(0)));
            // A file's default stream (`name::$DATA`) is the file's; a
            // folder's is denied (#2036).
            let (path, stream) = match crate::win32::crt::default_stream(&path) {
                Some(file) => (file.to_vec(), true),
                None => (path, false),
            };
            // A share's file (#479).
            if let Some(done) = crate::win32::netfs::attributes_ex(ctx, memory, &path, w(2)) {
                return ok(done);
            }
            crate::win32::system_files::provide(ctx, &path); // (#2349)
            let paths = crate::win32::crt::Paths::of(ctx);
            let found = crate::win32::slow::io(ctx, || {
                // (A link: its own attributes and times, 0 bytes, #1680.)
                let folder = |p: std::path::PathBuf| if stream && p.is_dir() { Err(5) } else { Ok(p) };
                paths.resolve(&path, crate::win32::security::FileOp::Read).and_then(folder).map(|p| match crate::win32::ntfile::symlink::own(&p) {
                    Some(link) => std::fs::symlink_metadata(&p).ok().map(|m| (link.attributes(), m, true)),
                    None => std::fs::metadata(&p).ok().map(|m| (crate::win32::fileattr::of(&p, &m), m, false)),
                })
            });
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] GetFileAttributesExW {:?}: {}", String::from_utf8_lossy(&path), if matches!(found, Ok(Some(_))) { "there" } else { "not there" });
            }
            match found {
                Err(code) => {
                    // A sandboxed process: its broker may ask for it
                    // (through its interception of NtQueryFullAttributesFile).
                    let text = String::from_utf8_lossy(&path).into_owned();
                    if let Some(found) = (code == 5).then(|| crate::win32::ntfile::brokered_attributes(ctx, memory, &text)).flatten() {
                        let _ = memory.write_bytes_at(w(2), &found.win32_data());
                        set_last_error(ctx, 0);
                        1
                    } else {
                        set_last_error(ctx, code);
                        0
                    }
                }
                Ok(None) => {
                    set_last_error(ctx, 2);
                    0
                }
                Ok(Some((attributes, meta, link))) => {
                    let (created, accessed, written) = crate::win32::kernel32::metadata_times(&meta);
                    let mut data = attributes.to_le_bytes().to_vec();
                    for time in [created, accessed, written] {
                        data.extend_from_slice(&time.to_le_bytes());
                    }
                    let size = if link { 0 } else { meta.len() };
                    data.extend_from_slice(&((size >> 32) as u32).to_le_bytes());
                    data.extend_from_slice(&(size as u32).to_le_bytes());
                    let _ = memory.write_bytes_at(w(2), &data);
                    1
                }
            }
        }
        // ANGLE (libGLESv2.dll) finds its own module with the A form.
        "GetModuleHandleExW" | "GetModuleHandleExA" => {
            // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: the module holding an address.
            let module = if args[0] & 4 != 0 {
                let address = args[1];
                std::iter::once((ctx.image_base, u32::MAX))
                    .chain(ctx.modules.borrow().iter().map(|m| (m.image_base, m.size)))
                    .filter(|(base, _)| address >= *base)
                    .max_by_key(|(base, _)| *base)
                    .map(|(base, _)| base)
                    .unwrap_or(ctx.image_base)
            } else {
                let module = if name == "GetModuleHandleExA" {
                    // (The name copied low when the program's is high.)
                    match w(1) {
                        high if high > u64::from(u32::MAX) => {
                            let bytes = crate::win32::read_cstr_at(memory, high);
                            temps.bytes(ctx, memory, &bytes)
                        }
                        _ => args[1],
                    }
                } else {
                    ansi_arg_at(ctx, memory, &mut temps, w(1))
                };
                call_a(ctx, memory, dll, "GetModuleHandleA", &[module], caller)
            };
            // (Where it runs: the high base of a program mapped twice, #1470.)
            let public = crate::win32::vmem::images::public_base(memory, module); // guard: values (a module's base)
            let _ = memory.write_ptr_at(w(2), public);
            u32::from(module != 0)
        }
        // ── USER32 ──
        "CharUpperW" | "CharLowerW" => {
            let upper = name == "CharUpperW";
            // (A character by value under 0x10000, else the string,
            // whole: a 64-bit program's may be above 4 GiB with a low
            // half under 0x10000, #2028.)
            if w(0) < 0x10000 {
                case_map(args[0] as u16, upper) as u32
            } else {
                let text: Vec<u16> = read_wstr_at(memory, w(0)).into_iter().map(|u| case_map(u, upper)).collect();
                write_wide_at(memory, w(0), &text, true);
                crate::win32::x64::give_back(ctx, w(0))
            }
        }
        // (The pointers they return whole: a 64-bit program's string may
        // be above 4 GiB, #2028.)
        "CharNextW" => {
            let unit = read_wide_n_at(memory, w(0), 1);
            crate::win32::x64::give_back(ctx, if unit.first().copied().unwrap_or(0) == 0 { w(0) } else { w(0) + 2 })
        }
        "CharPrevW" => crate::win32::x64::give_back(ctx, if w(1) > w(0) { w(1) - 2 } else { w(0) }),
        "SetWindowLongW" => {
            // GWL_WNDPROC (and DWL_DLGPROC on dialogs) set a Unicode procedure.
            if args[1] as i32 == -4 || (args[1] == 4 && !ctx.shared.borrow().x64) {
                mark_unicode(ctx, args[2]);
            }
            call_a(ctx, memory, dll, "SetWindowLongA", args, caller)
        }
        // (The message's wParam and lParam whole, as the call's arguments
        // or a call further out that relays them give them: a 64-bit
        // program's text may be above 4 GiB, #2076. What is handed on is
        // the whole value or OTW's copy, as the A call's own whole
        // arguments, #2066.)
        "CallWindowProcW" => {
            let (proc_va, hwnd, msg) = (args[0], args[1], args[2]);
            let (wparam, lparam) = crate::win32::x64::relayed_params(ctx, msg, args[3], args[4]);
            if proc_va != 0 && passes_wide(ctx, proc_va) {
                return ok(call_proc_as_is(ctx, memory, proc_va, hwnd, msg, wparam, lparam).unwrap_or(0));
            }
            convert_message(ctx, memory, false, hwnd, msg, wparam, lparam, |memory, wparam, lparam| {
                call_a_whole(ctx, memory, dll, "CallWindowProcA", &[u64::from(proc_va), u64::from(hwnd), u64::from(msg), wparam, lparam], caller)
            })
        }
        "DefMDIChildProcW" => {
            let (hwnd, msg) = (args[0], args[1]);
            let (wparam, lparam) = crate::win32::x64::relayed_params(ctx, msg, args[2], args[3]);
            convert_message(ctx, memory, false, hwnd, msg, wparam, lparam, |memory, wparam, lparam| {
                call_a_whole(ctx, memory, dll, "DefMDIChildProcA", &[u64::from(hwnd), u64::from(msg), wparam, lparam], caller)
            })
        }
        "DefFrameProcW" => {
            let (hwnd, client, msg) = (args[0], args[1], args[2]);
            let (wparam, lparam) = crate::win32::x64::relayed_params(ctx, msg, args[3], args[4]);
            convert_message(ctx, memory, false, hwnd, msg, wparam, lparam, |memory, wparam, lparam| {
                call_a_whole(ctx, memory, dll, "DefFrameProcA", &[u64::from(hwnd), u64::from(client), u64::from(msg), wparam, lparam], caller)
            })
        }
        "DefWindowProcW" | "SendMessageW" | "DefDlgProcW" => {
            let a_name = match name {
                "DefWindowProcW" => "DefWindowProcA",
                "SendMessageW" => "SendMessageA",
                _ => "DefDlgProcA",
            };
            let (hwnd, msg) = (args[0], args[1]);
            let (wparam, lparam) = crate::win32::x64::relayed_params(ctx, msg, args[2], args[3]);
            convert_message(ctx, memory, false, hwnd, msg, wparam, lparam, |memory, wparam, lparam| {
                // (A W sender's length or selection, #1588.)
                let mut send = || call_a_whole(ctx, memory, dll, a_name, &[u64::from(hwnd), u64::from(msg), wparam, lparam], caller);
                if a_name == "SendMessageA" { as_wide_sender(ctx, msg, send) } else { send() }
            })
        }
        "SendDlgItemMessageW" => {
            let (dialog, id, msg) = (args[0], args[1], args[2]);
            let (wparam, lparam) = crate::win32::x64::relayed_params(ctx, msg, args[3], args[4]);
            let control = call_a(ctx, memory, dll, "GetDlgItem", &[dialog, id], caller);
            convert_message(ctx, memory, false, control, msg, wparam, lparam, |memory, wparam, lparam| {
                as_wide_sender(ctx, msg, || call_a_whole(ctx, memory, dll, "SendDlgItemMessageA", &[u64::from(dialog), u64::from(id), u64::from(msg), wparam, lparam], caller))
            })
        }
        "RegisterClassW" | "RegisterClassExW" => {
            // A copy with ANSI menu and class names (WNDCLASS(EX) fields
            // 8 and 9, after cbSize in the Ex form).
            let ex = name == "RegisterClassExW";
            let (layout, first) = crate::win32::x64::window_class(ex);
            let size = layout.size(memory.ptr_size() == 8) as usize;
            let class = memory.read_bytes_at(w(0), size).unwrap_or_else(|| vec![0; size]);
            let copy = temps.bytes(ctx, memory, &class);
            let view = crate::win32::x64::View::new(memory, &layout, copy);
            let procedure = view.get_code(ctx, memory, first + 1);
            mark_unicode(ctx, procedure);
            for index in [first + 8, first + 9] {
                // (Whole: a 64-bit program's names may be above 4 GiB;
                // they were read at their low halves, #2076. An atom is
                // under 0x10000 whole.)
                let va = view.get(memory, index);
                let converted = ansi_arg_at(ctx, memory, &mut temps, va);
                view.set_wide(memory, index, u64::from(converted));
            }
            call_a(ctx, memory, dll, if ex { "RegisterClassExA" } else { "RegisterClassA" }, &[copy], caller)
        }
        "GetClassInfoW" | "GetClassInfoExW" => {
            // (The name and the WNDCLASS whole, #2076.)
            let class_name = ansi_arg_at(ctx, memory, &mut temps, w(1));
            let ex = name == "GetClassInfoExW";
            let a_name = if ex { "GetClassInfoExA" } else { "GetClassInfoA" };
            let result = call_a_whole(ctx, memory, dll, a_name, &[w(0), u64::from(class_name), w(2)], caller);
            if result != 0 {
                // Point the names back at the caller's string; no menu name.
                let (layout, first) = crate::win32::x64::window_class(ex);
                let view = crate::win32::x64::View::new_at(memory, &layout, w(2));
                view.set_wide(memory, first + 8, 0);
                view.set_wide(memory, first + 9, w(1));
            }
            result
        }
        "CreateDialogIndirectParamW" | "DialogBoxIndirectParamW" => {
            mark_unicode(ctx, args[3]);
            let a_name = if name == "CreateDialogIndirectParamW" { "CreateDialogIndirectParamA" } else { "DialogBoxIndirectParamA" };
            call_a(ctx, memory, dll, a_name, args, caller)
        }
        "SetWindowsHookExW" => {
            mark_unicode(ctx, args[1]);
            call_a(ctx, memory, dll, "SetWindowsHookExA", args, caller)
        }
        // (pvParam whole: a 64-bit program's may be above 4 GiB, #2028.)
        "SystemParametersInfoW" => match args[0] {
            // SPI_GETNONCLIENTMETRICS: five LOGFONTs in NONCLIENTMETRICS.
            0x29 => {
                let size = memory.read_u32_at(w(2)).unwrap_or(500);
                let temp = temps.zeroed(ctx, memory, 344);
                let _ = memory.write_u32(temp, 344);
                let result = call_a(ctx, memory, dll, "SystemParametersInfoA", &[0x29, 344, temp, 0], caller);
                let ansi = memory.read_bytes(temp, 344).unwrap_or_else(|| vec![0; 344]);
                let mut wide = ansi[..24].to_vec();
                wide[..4].copy_from_slice(&size.to_le_bytes());
                wide.extend(logfont_a_to_w(&ansi[24..84]));
                wide.extend_from_slice(&ansi[84..92]);
                wide.extend(logfont_a_to_w(&ansi[92..152]));
                wide.extend_from_slice(&ansi[152..160]);
                for start in [160, 220, 280] {
                    wide.extend(logfont_a_to_w(&ansi[start..start + 60]));
                }
                wide.resize(size.clamp(500, 504) as usize, 0);
                if wide.len() >= 504 {
                    // iPaddedBorderWidth (#896), or the one set (#1523).
                    wide[500..504].copy_from_slice(&ansi[340..344]);
                }
                let _ = memory.write_bytes_at(w(2), &wide);
                result
            }
            // SPI_SETNONCLIENTMETRICS: a NONCLIENTMETRICSW of 504 bytes or
            // 500 (without iPaddedBorderWidth); FALSE for another size or
            // none, the last error left alone (#1523).
            0x2A => {
                let size = if w(2) == 0 { 0 } else { memory.read_u32_at(w(2)).unwrap_or(0) };
                match (size == 500 || size == 504).then(|| memory.read_bytes_at(w(2), size as usize)).flatten() {
                    Some(wide) => {
                        let mut ansi = wide[..24].to_vec();
                        ansi.extend(logfont_w_to_a(&wide[24..116]));
                        ansi.extend_from_slice(&wide[116..124]);
                        ansi.extend(logfont_w_to_a(&wide[124..216]));
                        ansi.extend_from_slice(&wide[216..224]);
                        for start in [224, 316, 408] {
                            ansi.extend(logfont_w_to_a(&wide[start..start + 92]));
                        }
                        ansi.extend_from_slice(wide.get(500..504).unwrap_or(&[0; 4]));
                        ansi[..4].copy_from_slice(&344u32.to_le_bytes());
                        let temp = temps.zeroed(ctx, memory, 344);
                        let _ = memory.write_bytes(temp, &ansi);
                        call_a(ctx, memory, dll, "SystemParametersInfoA", &[0x2A, 344, temp, args[3]], caller) // guard: values (OTW's copy, fWinIni)
                    }
                    None => 0,
                }
            }
            // SPI_GETICONTITLELOGFONT
            0x1F => {
                let temp = temps.zeroed(ctx, memory, 60);
                let result = call_a(ctx, memory, dll, "SystemParametersInfoA", &[0x1F, 60, temp, 0], caller);
                let ansi = memory.read_bytes(temp, 60).unwrap_or_else(|| vec![0; 60]);
                let _ = memory.write_bytes_at(w(2), &logfont_a_to_w(&ansi));
                result
            }
            // SPI_SETICONTITLELOGFONT: a LOGFONTW (#1201).
            0x22 => match memory.read_bytes_at(w(2), 92) {
                Some(wide) if w(2) != 0 => {
                    let temp = temps.zeroed(ctx, memory, 60);
                    let _ = memory.write_bytes(temp, &logfont_w_to_a(&wide));
                    call_a(ctx, memory, dll, "SystemParametersInfoA", &[0x22, 60, temp, args[3]], caller) // guard: values (OTW's copy, fWinIni)
                }
                _ => 0,
            },
            // SPI_GETICONMETRICS, SPI_SETICONMETRICS: ICONMETRICSW is
            // four numbers and a LOGFONTW, 108 bytes that it must say
            // (#1201).
            0x2D | 0x2E if w(2) == 0 || memory.read_u32_at(w(2)) != Some(108) => 0,
            0x2D | 0x2E => {
                let temp = temps.zeroed(ctx, memory, 76);
                if args[0] == 0x2E {
                    let wide = memory.read_bytes_at(w(2), 108).unwrap_or_else(|| vec![0; 108]);
                    let mut ansi = wide[..16].to_vec();
                    ansi.extend(logfont_w_to_a(&wide[16..]));
                    let _ = memory.write_bytes(temp, &ansi);
                }
                let _ = memory.write_u32(temp, 76);
                let result = call_a(ctx, memory, dll, "SystemParametersInfoA", &[args[0], 76, temp, args[3]], caller); // guard: values (OTW's copy, fWinIni)
                if args[0] == 0x2D && result != 0 {
                    let ansi = memory.read_bytes(temp, 76).unwrap_or_else(|| vec![0; 76]);
                    let mut wide = ansi[..16].to_vec();
                    wide[..4].copy_from_slice(&108u32.to_le_bytes());
                    wide.extend(logfont_a_to_w(&ansi[16..]));
                    let _ = memory.write_bytes_at(w(2), &wide);
                }
                result
            }
            // SPI_SETDESKWALLPAPER: the picture's path (or NULL, or -1),
            // whole (`path_arg`, #782).
            0x14 => {
                let mut a_args = args.to_vec();
                if args[2] != u32::MAX {
                    a_args[2] = path_arg_at(ctx, memory, &mut temps, w(2));
                }
                call_a(ctx, memory, dll, "SystemParametersInfoA", &a_args, caller)
            }
            // SPI_GETDESKWALLPAPER: uiParam is the buffer's size in
            // characters; the path whole, not its code-page form (#782).
            0x73 => {
                if w(2) == 0 || args[1] == 0 {
                    0
                } else {
                    let size = args[1].min(32768);
                    let (result, mut wide) = a_path_out(ctx, memory, dll, "SystemParametersInfoA", &[0x73, 0, 0, u64::from(args[3])], 2, Some(1), caller);
                    wide.truncate(size as usize - 1);
                    write_wide_at(memory, w(2), &wide, true);
                    result
                }
            }
            // HIGHCONTRASTW: its scheme's name is Unicode (#553).
            0x42 | 0x43 => crate::win32::access::system_parameter(ctx, memory, args[0], w(2), args[3], true).unwrap_or(0),
            _ => call_a(ctx, memory, dll, "SystemParametersInfoA", args, caller),
        },
        // DrawStateW(hdc, brush, output proc, lData, wData, x, y, cx, cy,
        // flags) of a text: wData its length, 0 up to its NUL; -1 draws
        // nothing and is TRUE (Windows, #2003). Icons, bitmaps and
        // output procedures are not drawn yet (FALSE).
        "DrawStateW" => {
            use crate::win32::user::{DST_PREFIXTEXT, DST_TEXT};
            let kind = args[9] & 0xF;
            if kind == DST_TEXT || kind == DST_PREFIXTEXT {
                let length = args[4] as i32;
                let text = match length {
                    -1 => Vec::new(),
                    0 => counted(memory, w(3), u32::MAX),
                    _ => counted(memory, w(3), args[4]),
                };
                crate::win32::user::draw_state_text(ctx, memory, args[0], &text, args[5] as i32, args[6] as i32, args[9])
            } else {
                0
            }
        }
        "GrayStringW" => {
            // lpData is a string only without an output procedure.
            // (The output procedure's lpData passed on whole, #2066.)
            let mut a_args = crate::win32::x64::whole_args(ctx, args);
            if args[2] == 0 && w(3) >= 0x10000 {
                let text = counted(memory, w(3), if args[4] == 0 { u32::MAX } else { args[4] });
                a_args[3] = u64::from(temps.bytes(ctx, memory, &wide_to_ansi(&text)));
            }
            call_a_whole(ctx, memory, dll, "GrayStringA", &a_args, caller)
        }
        "GetClassLongW" | "GetClassLongA" => {
            let shared = ctx.shared.borrow();
            let class = shared
                .gui
                .window(args[0])
                .and_then(|w| shared.gui.classes.iter().find(|c| c.name.eq_ignore_ascii_case(&w.class)));
            match class {
                // A LONG of the class's extra bytes (#308).
                Some(_) if args[1] as i32 >= 0 => {
                    drop(shared);
                    crate::win32::user::class_extra(ctx, args[0], args[1], 4, None).unwrap_or(0) as u32
                }
                Some(class) => match args[1] as i32 {
                    -8 => class.menu_name,
                    -10 => class.background,
                    -12 => class.cursor,
                    -14 => class.icon,
                    // GCLP_HICONSM (#875).
                    -34 => class.small_icon(),
                    -16 => class.instance,
                    -18 => class.wnd_extra,
                    -20 => class.cls_extra,
                    -24 => class.wndproc,
                    -26 => class.style,
                    -32 => class.atom,
                    _ => 0,
                },
                None => 0,
            }
        }
        "FindWindowExW" | "FindWindowExA" => {
            // FindWindowEx(parent, after, class, title)
            let wide = name == "FindWindowExW";
            // (The names whole: a 64-bit program's above 4 GiB with a low
            // half under 0x10000 is no atom, #2028.)
            let mut text = |va: u64| -> Option<String> {
                (va != 0).then(|| {
                    if wide {
                        String::from_utf16_lossy(&read_wstr_at(memory, va))
                    } else {
                        ansi_to_string(&crate::win32::read_cstr_at(memory, va))
                    }
                })
            };
            let class = if w(2) != 0 && w(2) < 0x10000 {
                Some(crate::win32::user::class_name_of_atom(ctx, args[2]))
            } else {
                text(w(2))
            };
            let title = text(w(3));
            crate::win32::user::find_any_window(ctx, args[0], args[1], class.as_deref(), title.as_deref())
        }
        "MonitorFromWindow" => 0x0001_0001,
        "GetMonitorInfoW" | "GetMonitorInfoA" => {
            // MONITORINFO: rcMonitor, rcWork, dwFlags (MONITORINFOF_PRIMARY).
            let (width, height) = ctx.shared.borrow().gui.screen;
            // (The MONITORINFO whole, #2028.)
            let size = memory.read_u32_at(w(1)).unwrap_or(40);
            let mut info = Vec::new();
            let work = crate::win32::user::work_area(&ctx.shared.borrow().gui);
            for value in [0, 0, width, height, work.left, work.top, work.right, work.bottom, 1] {
                info.extend_from_slice(&(value as u32).to_le_bytes());
            }
            let _ = memory.write_bytes_at(w(1) + 4, &info);
            if size >= 72 {
                if name == "GetMonitorInfoW" {
                    write_wide_at(memory, w(1) + 40, &"\\\\.\\DISPLAY1".encode_utf16().collect::<Vec<_>>(), true);
                } else {
                    let _ = memory.write_bytes_at(w(1) + 40, b"\\\\.\\DISPLAY1\0");
                }
            }
            1
        }
        // Another handle that draws alike (icon2106.c, #2106); one OTW
        // keeps nothing of (a system cursor's): the same.
        "CopyIcon" => crate::win32::user::icon_planes::copy_icon(ctx, args[0], (0, 0)).unwrap_or(args[0]),
        // ── GDI32 ──
        "CreateFontIndirectW" => {
            let wide = memory.read_bytes_at(w(0), 92).unwrap_or_else(|| vec![0; 92]);
            let font = temps.bytes(ctx, memory, &logfont_w_to_a(&wide));
            call_a(ctx, memory, dll, "CreateFontIndirectA", &[font], caller)
        }
        "GetObjectW" => {
            // Fonts return a LOGFONTW; other objects are the same in A and W.
            // (As calls of OTW's own: GetObjectA takes its buffer whole,
            // and the program's call has as many arguments.)
            let size = crate::win32::x64::as_call(ctx, &[u64::from(args[0]), 0, 0], || call_a(ctx, memory, dll, "GetObjectA", &[args[0], 0, 0], caller)); // guard: values (a handle)
            // (An extended pen with nine style entries is 60 bytes too.)
            let font = matches!(ctx.shared.borrow().gdi.objects.get(&args[0]), Some(crate::win32::gdi::GdiObject::Font(_)));
            if size == 60 && font {
                if w(2) == 0 {
                    92
                } else {
                    let temp = temps.zeroed(ctx, memory, 60);
                    crate::win32::x64::as_call(ctx, &[u64::from(args[0]), 60, u64::from(temp)], || call_a(ctx, memory, dll, "GetObjectA", &[args[0], 60, temp], caller)); // guard: values (a handle, a low copy)
                    let ansi = memory.read_bytes(temp, 60).unwrap_or_else(|| vec![0; 60]);
                    let wide = logfont_a_to_w(&ansi);
                    let _ = memory.write_bytes_at(w(2), &wide[..wide.len().min(args[1] as usize)]);
                    (args[1]).min(92)
                }
            } else {
                call_a(ctx, memory, dll, "GetObjectA", args, caller)
            }
        }
        "EnumFontFamiliesExW" => {
            // (The LOGFONTW whole, #2028.)
            let filter = (w(1) != 0).then(|| {
                let face = memory.read_bytes_at(w(1) + 28, 64).unwrap_or_default();
                let units: Vec<u16> = face.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
                wide_to_ansi(&units)
            });
            // lfCharSet (DEFAULT_CHARSET where no LOGFONT is given).
            let charset = if w(1) != 0 { memory.read_bytes_at(w(1) + 23, 1).map_or(1, |b| b[0]) } else { 1 };
            let request = crate::win32::gdi::EnumRequest::new(crate::win32::gdi::EnumCall::Ex, filter, charset);
            crate::win32::gdi::enum_font_families(ctx, memory, &request, args[2], w(3), true)
        }
        // ── SHLWAPI ──
        // (The paths whole, #2028; a pointer into one comes back whole
        // through `x64::derived`.)
        "PathFindFileNameW" => {
            let path = read_wstr_at(memory, w(0));
            let start = path.iter().rposition(|&u| u == b'\\' as u16 || u == b'/' as u16 || u == b':' as u16).map(|i| i + 1).unwrap_or(0);
            args[0] + start as u32 * 2
        }
        "PathFindExtensionW" => {
            let path = read_wstr_at(memory, w(0));
            let name_start = path.iter().rposition(|&u| u == b'\\' as u16).map(|i| i + 1).unwrap_or(0);
            let dot = path[name_start..].iter().rposition(|&u| u == b'.' as u16).map(|i| i + name_start);
            args[0] + dot.unwrap_or(path.len()) as u32 * 2
        }
        "PathIsUNCW" => {
            let path = read_wstr_at(memory, w(0));
            u32::from(path.starts_with(&[b'\\' as u16, b'\\' as u16]))
        }
        "PathStripToRootW" => {
            let path = read_wstr_at(memory, w(0));
            let root: Vec<u16> = if path.len() >= 2 && path[1] == b':' as u16 {
                let mut root = path[..2].to_vec();
                root.push(b'\\' as u16);
                root
            } else {
                path.iter().take_while(|&&u| u != b'\\' as u16).copied().collect()
            };
            write_wide_at(memory, w(0), &root, true);
            u32::from(!root.is_empty())
        }
        "PathFileExistsW" => {
            let path = crate::win32::crt::wide_path(&read_wstr_at(memory, w(0)));
            u32::from(crate::win32::crt::host_path_in(ctx, &path).is_some_and(|p| p.exists()))
        }
        "PathRemoveFileSpecW" => {
            let path = read_wstr_at(memory, w(0));
            match path.iter().rposition(|&u| u == b'\\' as u16) {
                Some(index) => {
                    let keep = if index == 2 && path.get(1) == Some(&(b':' as u16)) { 3 } else { index };
                    write_wide_at(memory, w(0), &path[..keep], true);
                    u32::from(keep < path.len())
                }
                None => 0,
            }
        }
        "PathAddBackslashW" => {
            let mut path = read_wstr_at(memory, w(0));
            if path.last() != Some(&(b'\\' as u16)) {
                path.push(b'\\' as u16);
                write_wide_at(memory, w(0), &path, true);
            }
            args[0] + path.len() as u32 * 2
        }
        // A path with a space in quotes (it fits in MAX_PATH), as a
        // command line or a service's ImagePath wants it; and back.
        "PathQuoteSpacesW" => {
            let path = read_wstr_at(memory, w(0));
            if path.contains(&(b' ' as u16)) && path.len() + 3 <= 260 {
                let quoted: Vec<u16> = [b'"' as u16].into_iter().chain(path).chain([b'"' as u16]).collect();
                write_wide_at(memory, w(0), &quoted, true);
                1
            } else {
                0
            }
        }
        "PathUnquoteSpacesW" => {
            let path = read_wstr_at(memory, w(0));
            if path.len() >= 2 && path.first() == Some(&(b'"' as u16)) && path.last() == Some(&(b'"' as u16)) {
                write_wide_at(memory, w(0), &path[1..path.len() - 1], true);
                1
            } else {
                0
            }
        }
        "PathAppendW" | "PathCombineW" => {
            let (target, first, second) = if name == "PathAppendW" { (0, 0, 1) } else { (0, 1, 2) };
            let mut path = read_wstr_at(memory, w(first));
            let more = read_wstr_at(memory, w(second));
            if !path.is_empty() && path.last() != Some(&(b'\\' as u16)) && more.first() != Some(&(b'\\' as u16)) {
                path.push(b'\\' as u16);
            }
            path.extend(more);
            write_wide_at(memory, w(target), &path, true);
            if name == "PathAppendW" { 1 } else { args[target] }
        }
        // ── SHELL32 ──
        "SHGetSpecialFolderLocation" => {
            // The desktop and virtual folders as class items; file-system
            // folders by path.
            match crate::win32::shellfolder::special_items(args[1]).or_else(|| {
                special_folder(ctx, args[1]).and_then(|path| crate::win32::shellfolder::path_items("", &path))
            }) {
                Some(list) => {
                    let pidl = crate::win32::shellfolder::alloc_list(ctx, memory, &list);
                    let _ = memory.write_ptr_at(w(2), u64::from(pidl));
                    0
                }
                None => {
                    let _ = memory.write_ptr_at(w(2), 0);
                    0x8000_4005 // E_FAIL
                }
            }
        }
        // (The list is OTW's, in the process heap.)
        "SHGetPathFromIDListW" => match pidl_path(memory, args[0]) { // guard: values (an item list OTW made)
            Some(path) => {
                // (The whole name, #703: not through the code page; at
                // the buffer's whole address, #2028.)
                write_wide_at(memory, w(1), &path.encode_utf16().collect::<Vec<_>>(), true);
                1
            }
            None => 0,
        },
        // (The ID list, its form, the string out: at its whole address.)
        "SHGetNameFromIDList" => crate::win32::shellfolder::name_from_id_list(ctx, memory, w(0), args[1], w(2)),
        "SHGetSpecialFolderPathW" | "SHGetFolderPathW" => {
            let (csidl, out) = if name == "SHGetFolderPathW" { (args[1] & 0xFF, w(4)) } else { (args[2] & 0xFF, w(1)) };
            match special_folder(ctx, csidl) {
                Some(path) => {
                    let _ = crate::win32::crt::resolve(ctx, path.as_bytes(), crate::win32::security::FileOp::Write).map(std::fs::create_dir_all);
                    write_wide_at(memory, out, &path.encode_utf16().collect::<Vec<_>>(), true);
                    if name == "SHGetFolderPathW" { 0 } else { 1 }
                }
                None => {
                    if name == "SHGetFolderPathW" { 0x8000_4005 } else { 0 }
                }
            }
        }
        "ILFree" => {
            // (A list above 4 GiB is no block of OTW's heap: the one at
            // its low half stays, #2028.)
            if let Ok(list) = u32::try_from(w(0)) {
                ctx.shared.borrow_mut().heap.free(list);
            }
            0
        }
        "SHBrowseForFolderW" => 0, // cancelled
        // (A void function: OTW keeps no list of recent documents. Sublime
        // Text imports it, #1914.)
        "SHChangeNotify" | "SHAddToRecentDocs" => 0,
        "ShellExecuteW" => {
            // (The texts at their whole addresses, #2028.)
            let operation = if w(1) == 0 { String::new() } else { String::from_utf8_lossy(&wide_to_ansi(&read_wstr_at(memory, w(1)))).into_owned() };
            // (The file and the folder are paths: UTF-8, whole, #706.)
            let file = String::from_utf16_lossy(&read_wstr_at(memory, w(2)));
            let opens = operation.is_empty() || operation.eq_ignore_ascii_case("open") || operation.eq_ignore_ascii_case("runas");
            // (The parameters too: the program's command line whole, #726.)
            let parameters = if w(3) == 0 { Vec::new() } else { crate::win32::crt::wide_path(&read_wstr_at(memory, w(3))) };
            let directory = if w(4) == 0 { Vec::new() } else { crate::win32::crt::wide_path(&read_wstr_at(memory, w(4))) };
            // A shortcut: its target, with its arguments and folder (#1820).
            // (And its show command, #1829.)
            let (file, parameters, directory, show, link) = crate::win32::lnk::for_shell_execute(ctx, file.into_bytes(), parameters, directory, args[5]);
            let file = String::from_utf8_lossy(&file).into_owned();
            // A folder: the shell's folder window (#122).
            if crate::win32::explorer::shell_execute(ctx, operation.as_bytes(), file.as_bytes(), &directory) {
                return ok(42);
            }
            // A document: the program associated with it opens it.
            let (opened, parameters) = crate::win32::assoc::for_shell_execute(ctx, operation.as_bytes(), file.as_bytes(), &parameters, &directory);
            // A picture no program that is there opens: the shell's picture
            // viewer (#1031). Explorer, Task Manager: the shell (#2400).
            if crate::win32::explorer::open_picture(ctx, operation.as_bytes(), file.as_bytes(), &directory, &opened) || crate::win32::explorer::open_shell_program(ctx, operation.as_bytes(), file.as_bytes(), &directory, &opened, &parameters) {
                return ok(42);
            }
            let file = String::from_utf8_lossy(&opened).into_owned();
            if opens && crate::win32::sync::is_program(file.as_bytes()) {
                let started = crate::win32::sync::shell_start(ctx, memory, operation.as_bytes(), file.as_bytes(), &parameters, &directory, show, link);
                let (value, error) = crate::win32::security::elevation::shell_execute_result(started.map(|_| ()));
                if error != 0 {
                    ctx.shared.borrow_mut().last_error = error;
                }
                return ok(value);
            }
            // The shell asks which registered program opens it (#593).
            if crate::win32::explorer::offer_url_choice(ctx, operation.as_bytes(), file.as_bytes()) {
                return ok(42);
            }
            if crate::win32::assoc::unopened_url(file.as_bytes()) {
                ctx.shared.borrow_mut().last_error = 1155; // ERROR_NO_ASSOCIATION
                return ok(31); // SE_ERR_NOASSOC
            }
            eprintln!("[shell] ShellExecute {operation:?} {file:?} (only programs are started)");
            42 // > 32: success
        }
        // ── OLE32, OLEACC, WINSPOOL ──
        "CoCreateGuid" => {
            let seed = ctx.shared.borrow().started.elapsed().as_nanos() as u64 ^ 0x9E37_79B9_7F4A_7C15;
            let mut bytes = Vec::with_capacity(16);
            let mut state = seed;
            for _ in 0..16 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                bytes.push(state as u8);
            }
            let _ = memory.write_bytes_at(w(0), &bytes);
            0
        }
        "LresultFromObject" => 0,
        "CreateStdAccessibleObject" => 0x8000_4001, // E_NOTIMPL
        // The printer (#644).
        "OpenPrinterW" | "DocumentPropertiesW" | "GetDefaultPrinterW" | "EnumPrintersW" => crate::win32::gdi::printer::winspool(ctx, memory, name, args).unwrap_or(0),
        // ── COMCTL32 ──
        "InitCommonControlsEx" => 1,
        "InitCommonControls" => 0,
        _ => {
            temps.free(ctx);
            return None;
        }
    };
    temps.free(ctx);
    ok(value)
}

/// Paths of the special folders (`CSIDL_*`).
pub(crate) fn special_folder(ctx: &ApiContext, csidl: u32) -> Option<String> {
    // CSIDL_SYSTEM: the system folder the process is told (System32,
    // which is SysWOW64 for it, for a 32-bit program under WOW64).
    if csidl & 0xFF == 0x25 {
        return Some(crate::win32::system_directory(ctx).to_string());
    }
    // CSIDL_PROGRAM_FILES, CSIDL_PROGRAM_FILES_COMMON: the (x86) folders
    // for a 32-bit program under WOW64 (#483).
    if crate::win32::wow64(ctx) {
        match csidl & 0xFF {
            0x26 => return Some(crate::win32::PROGRAM_FILES_X86.to_string()),
            0x2B => return Some(format!("{}\\Common Files", crate::win32::PROGRAM_FILES_X86)),
            _ => {}
        }
    }
    let token = ctx.shared.borrow().token.clone();
    crate::win32::security::profile::special_folder(&token, csidl)
}

/// An item ID list for a file-system path (see `shellfolder`).
pub(crate) fn make_pidl(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str) -> u32 {
    let list = crate::win32::shellfolder::path_items("", path).unwrap_or_default();
    crate::win32::shellfolder::alloc_list(ctx, memory, &list)
}

pub(crate) fn pidl_path(memory: &mut dyn GuestMemory, pidl: u32) -> Option<String> {
    crate::win32::shellfolder::pidl_path(memory, pidl)
}
