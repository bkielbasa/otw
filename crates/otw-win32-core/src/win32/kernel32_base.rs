//! KERNEL32's first functions: the ones the first programs needed.

#[allow(unused_imports)]

use crate::platform as std;

#[allow(unused_imports)]

use crate::platform::prelude::*;
use super::*;

/// Windows 95 RTM's private GetProcessDword selector values, recovered from
/// the genuine KERNEL32 dispatch table at RVA 0x4132 and the callers in
/// GDI32. The negative indexes used by GDI32 are Win16-compatible aliases.
pub(super) fn get_process_dword(index: u32) -> u32 {
    match index as i32 {
        // GDI32 tests these for the 0x400 and 0x200000 feature groups.
        -44 | 0x400 => 0x400,
        -56 => 0x200000,
        // Common Win95 flags queried through this private export.
        0..=3 => 0,
        _ => 0,
    }
}

const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    if let Some(count) = crate::win32::kernel32::arg_count(name) {
        return Some(count);
    }
    Some(match name {
        "GetCommandLineA" | "GetLastError" | "GetVersion" | "GetCurrentThreadId"
        | "TlsAlloc" => 0,
        "TlsGetValue"
        | "TlsFree"
        | "DisableThreadLibraryCalls"
        | "ExitThread"
        | "SetErrorMode"
        | "CloseHandle"
        | "LoadLibraryA"
        | "GetDriveTypeA"
        | "GetFileAttributesA" => 1,
        "TlsSetValue" | "GetProcAddress" | "WaitForSingleObject" => 2,
        "ExitProcess"
        | "GetModuleHandleA"
        | "GetStartupInfoA"
        | "GetStdHandle"
        | "LocalLock"
        | "LocalUnlock"
        | "LocalFree"
        | "GlobalLock"
        | "GlobalUnlock"
        | "GlobalFree"
        | "FindClose"
        | "_lclose"
        | "DeleteFileA"
        | "EnterCriticalSection"
        | "LeaveCriticalSection"
        | "InitializeCriticalSection"
        | "DeleteCriticalSection" => 1,
        "GetWindowsDirectoryA" | "GetSystemDirectoryA" | "LocalAlloc" | "GlobalAlloc" => 2,
        "lstrlenA" | "lstrlenW" => 1,
        "lstrcmpA" | "lstrcmpiA" | "lstrcatA" | "lstrcpyA" | "_lcreat" | "_lopen" => 2,
        "lstrcpynA" | "LocalReAlloc" | "_lwrite" | "_llseek" | "_lread" | "GetLocaleInfoA" => {
            if name == "GetLocaleInfoA" {
                4
            } else {
                3
            }
        }
        "CreateEventA" => 4,
        "CreateFileA" | "FindFirstFileA" => {
            if name == "CreateFileA" {
                7
            } else {
                2
            }
        }
        "GetVolumeInformationA" => 8,
        "GetLocalTime" => 1,
        "GetTimeFormatA" | "GetDateFormatA" | "MultiByteToWideChar" => 6,
        "WriteFile" => 5,
        _ => return None,
    })
}

pub(super) fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
) -> Option<ApiOutcome> {
    let name = name_of(name)?;
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    if crate::win32::kernel32::arg_count(name).is_some() {
        return crate::win32::kernel32::dispatch(ctx, memory, name, args);
    }
    // An argument whole: a 64-bit program's pointers may be above 4 GiB
    // (#2028).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);

    let outcome = match name {
        // The guest is single-threaded and loader-private initialization is
        // synthetic. Real Win95 EnterCriticalSection raises 0xC0000005 when
        // it sees an uninitialised section (SHELL32's skipped DllMain would
        // have initialised several); no-op handlers preserve the observable
        // single-threaded behaviour without entering KERNEL32's 16-bit
        // exception-reporting thunk.
        "EnterCriticalSection"
        | "LeaveCriticalSection"
        | "InitializeCriticalSection"
        | "DeleteCriticalSection" => ApiOutcome::new(0, count),
        "GetModuleHandleA" => {
            ApiOutcome::new(if args[0] == 0 { ctx.image_base } else { 0 }, count)
        }
        "GetCommandLineA" => ApiOutcome::new(ctx.command_line_va, count),
        // Windows 95 RTM: major 4, minor 0, build 950.
        // Windows 95 4.00.950: the high bit marks Windows 95, not NT.
        "GetVersion" => {
            let v = crate::win32::unicode::compat_version(ctx);
            // Windows 95 sets the top bit (not NT) and leaves the build high word.
            let value = if v.platform == 2 { v.build << 16 | v.minor << 8 | v.major } else { 0xC3B6_0004 };
            ApiOutcome::new(value, count)
        }
        // (The buffer whole: a 64-bit program's above 4 GiB, #2028.)
        "GetWindowsDirectoryA" => {
            ApiOutcome::new(copy_path_at(memory, arg(0), args[1], b"C:\\WINDOWS"), count)
        }
        // A 32-bit program told it runs on 64-bit Windows 10 is told
        // System32, which is SysWOW64 for it (its 32-bit DLLs under
        // the same names as the 64-bit ones, #37); 64-bit programs
        // and Windows 95 ones, SYSTEM.
        "GetSystemDirectoryA" => ApiOutcome::new(
            copy_path_at(memory, arg(0), args[1], system_directory(ctx).as_bytes()),
            count,
        ),
        // The guest has one fixed hard disk. Genuine GetDriveTypeA calls a
        // protected-mode IFSMgr VxD service that the VM does not provide.
        "GetDriveTypeA" => {
            let path = read_cstr_at(memory, arg(0));
            // A share's root, a drive mapped to one (#479).
            if let Some(kind) = crate::win32::netfs::drive_type(ctx, &path) {
                return Some(ApiOutcome::new(kind, count));
            }
            // C: (and D:, when a program came from elsewhere) are fixed
            // disks; A: and B: floppies; others do not exist.
            let letter = path.first().map(u8::to_ascii_uppercase).unwrap_or(b'C');
            // One a program defined as a folder: that folder's (#2260).
            if let Some(there) = crate::win32::crt::defined_folder_is_there(letter).filter(|_| path.get(1) == Some(&b':')) {
                return Some(ApiOutcome::new(if there { 3 } else { 1 }, count));
            }
            let kind = match letter {
                b'A' | b'B' => 2,
                b'C' => 3,
                b'D'..=b'Z' if crate::win32::crt::drive_letter_root(letter).is_some() => 3,
                _ if !letter.is_ascii_alphabetic() => 3,
                _ => 1, // DRIVE_NO_ROOT_DIR
            };
            ApiOutcome::new(kind, count)
        }
        // Genuine GetVolumeInformationA enters the same IFSMgr VxD path.
        // SHELL32 only uses the returned flags to classify the drive, so
        // synthetic FAT32 data is observationally sufficient here.
        "GetVolumeInformationA" => {
            if arg(0) != 0 {
                let path = crate::win32::crt::read_path_at(ctx, memory, arg(0));
                if let Some(done) = crate::win32::netfs::volume_information(ctx, memory, &path, args) {
                    return Some(ApiOutcome::new(done, count));
                }
            }
            // Another drive says what it is (an NTFS disk, say).
            let letter = if arg(0) != 0 { read_cstr_at(memory, arg(0)).first().copied().unwrap_or(b'C') } else { b'C' };
            // (One a program defined as a folder that is not there, #2260.)
            if crate::win32::crt::defined_folder_is_there(letter) == Some(false) {
                ctx.shared.borrow_mut().last_error = 2; // ERROR_FILE_NOT_FOUND
                return Some(ApiOutcome::new(0, count));
            }
            let (system, label) = crate::win32::crt::drive_file_system(letter);
            if arg(1) != 0 && args[2] > 0 {
                // (Within the buffer; GetVolumeInformationW gives it whole,
                // the code page's characters or not, #2694.)
                let room = args[2] as usize - 1;
                let mut ansi = crate::win32::crt::path_out(ctx, memory, label.as_bytes());
                ansi.truncate(room);
                let units: Vec<u16> = label.encode_utf16().take(room).collect();
                crate::win32::unicode::wide_reply(ctx, &ansi, &units);
                let _ = write_cstr_at(memory, arg(1), &ansi);
            }
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), 0x1234_5678);
            }
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), 255);
            }
            if arg(5) != 0 {
                let _ = memory.write_u32_at(arg(5), 0x0000_001f);
            }
            if arg(6) != 0 && args[7] > 0 {
                let _ = write_cstr_at(memory, arg(6), system.as_bytes());
            }
            ApiOutcome::new(1, count)
        }
        // There is no host-mounted guest file behind the synthetic drives,
        // so SHELL32's AutoRun.inf probe must observe a missing file.
        "GetFileAttributesA" => ApiOutcome::new(INVALID_FILE_ATTRIBUTES, count),
        "GetStartupInfoA" => {
            // STARTUPINFO, in the process's layout: the show command it
            // was started with (#1829), the rest zero.
            crate::win32::sync::write_startup_info(ctx, memory, arg(0), false);
            ApiOutcome::new(0, count)
        }
        "GetStdHandle" => {
            // Its own (a pipe or file its parent gave it), else the
            // console's. NULL for none: its parent gave it none (#1224),
            // or CloseHandle closed it (#1231).
            let index = crate::win32::no_handle::std_index(args[0]);
            if index.is_some_and(|i| ctx.shared.borrow().std_none[i]) {
                return Some(ApiOutcome::new(0, count));
            }
            let own = match args[0] {
                STD_INPUT_HANDLE => ctx.shared.borrow().std_handles[0],
                STD_OUTPUT_HANDLE => ctx.shared.borrow().std_handles[1],
                STD_ERROR_HANDLE => ctx.shared.borrow().std_handles[2],
                _ => 0,
            };
            if own != 0 {
                return Some(ApiOutcome::new(own, count));
            }
            let Some(index) = index else { return Some(ApiOutcome::new(0, count)) };
            // The console's: a handle of its own, as on Windows, still
            // answered once CloseHandle closed it (#1244); without one,
            // the value (OTW's own output).
            if ctx.shared.borrow().console_std_closed[index] || crate::win32::console::is_console(ctx, args[0]) {
                return Some(ApiOutcome::new(crate::win32::console::STD_HANDLES[index], count));
            }
            ApiOutcome::new(args[0], count)
        }
        "WriteFile" => write_file(memory, args, (arg(1), arg(3)), count),
        "GetLastError" => {
            let error = ctx.shared.borrow().last_error;
            ApiOutcome::new(error, count)
        }
        "TlsAlloc" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.tls_slots.iter().position(Option::is_none) {
                Some(index) => {
                    shared.tls_slots[index] = Some(0);
                    shared.last_error = 0;
                    drop(shared);
                    sync::tls32_clear(ctx, memory, index as u32);
                    ApiOutcome::new(index as u32, count)
                }
                None => {
                    shared.last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
                    ApiOutcome::new(u32::MAX, count)
                }
            }
        }
        "TlsSetValue" => {
            let mut shared = ctx.shared.borrow_mut();
            let index = args[0] as usize;
            if let Some(slot) = shared.tls_slots.get_mut(index) {
                *slot = Some(args[1]);
                shared.last_error = 0;
                drop(shared);
                sync::tls32_mirror(ctx, memory, args[0], args[1]);
                ApiOutcome::new(1, count)
            } else {
                shared.last_error = 87; // ERROR_INVALID_PARAMETER
                ApiOutcome::new(0, count)
            }
        }
        "TlsGetValue" => {
            let mut shared = ctx.shared.borrow_mut();
            let index = args[0] as usize;
            let value = shared
                .tls_slots
                .get(index)
                .and_then(|slot| *slot)
                .unwrap_or(0);
            // A successful TlsGetValue always clears the last error.
            shared.last_error = 0;
            ApiOutcome::new(value, count)
        }
        "TlsFree" => {
            let mut shared = ctx.shared.borrow_mut();
            let index = args[0] as usize;
            if let Some(slot) = shared.tls_slots.get_mut(index) {
                *slot = None;
                shared.last_error = 0;
                ApiOutcome::new(1, count)
            } else {
                shared.last_error = 87;
                ApiOutcome::new(0, count)
            }
        }
        // Single-threaded guest: no per-DLL thread notification is needed.
        "DisableThreadLibraryCalls" => ApiOutcome::new(1, count),
        "ExitProcess" => crate::win32::dll_notices::exit_process(ctx, memory, args[0], count),
        "ExitThread" => {
            registry::flush();
            crate::win32::security::object_acl::flush();
            ApiOutcome {
                wide: None,
                value: 0,
                arg_count: count,
                exit_code: Some(args[0]),
            }
        }
        "GetProcAddress" => {
            // (The name whole: a 64-bit program's above 4 GiB whose low
            // half is under 0x10000 is a name, not an ordinal, #2028.)
            let requested = if arg(1) < 0x10000 {
                None
            } else {
                Some(String::from_utf8_lossy(&read_cstr_at(memory, arg(1))).into_owned())
            };
            let import = match &requested {
                Some(name) => ImportName::ByName(name.clone()),
                None => ImportName::Ordinal(args[1] as u16),
            };
            match proc_address(ctx, memory, args[0], &import) {
                Some(address) => {
                    if std::env::var_os("OTW_TRACE_MODULES").is_some() {
                        eprintln!("[module] GetProcAddress({:#x}, {}) = {address:#x}", args[0], import.display());
                    }
                    ApiOutcome::new(address, count)
                }
                None => {
                    if std::env::var_os("OTW_TRACE_MODULES").is_some() {
                        eprintln!("[module] GetProcAddress({:#x}, {}) not found", args[0], import.display());
                    }
                    // ERROR_PROC_NOT_FOUND; ERROR_MOD_NOT_FOUND of a DLL
                    // that was unloaded (#2599).
                    let error = if crate::win32::unload::was_unloaded(ctx, args[0]) { 126 } else { 127 };
                    ctx.shared.borrow_mut().last_error = error;
                    ApiOutcome::new(0, count)
                }
            }
        }
        "LoadLibraryA" => {
            let name = String::from_utf8_lossy(&crate::win32::crt::read_path_at(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0))).into_owned();
            if let Some(module) = ctx
                .modules
                .borrow().iter()
                .find(|module| module.name.eq_ignore_ascii_case(&name))
            {
                ApiOutcome::new(module.image_base, count)
            } else {
                ctx.shared.borrow_mut().last_error = 126; // ERROR_MOD_NOT_FOUND
                ApiOutcome::new(0, count)
            }
        }
        // The new mode; the old one back (GetErrorMode reads it).
        "SetErrorMode" => ApiOutcome::new(std::mem::replace(&mut ctx.shared.borrow_mut().error_mode, args[0]), count),
        "GetCurrentThreadId" => ApiOutcome::new(memory.current_thread(), count),
        "CloseHandle" | "WaitForSingleObject" => ApiOutcome::new(0, count),
        "CreateEventA" => {
            let handle = ctx.shared.borrow_mut().stand_in("event").unwrap_or(0);
            ApiOutcome::new(handle, count)
        }

        "LocalAlloc" | "GlobalAlloc" => {
            let size = args[1];
            let address = ctx.shared.borrow_mut().bump_alloc(size);
            ApiOutcome::new(address, count)
        }
        "LocalLock" | "GlobalLock" => ApiOutcome::new(args[0], count),
        "LocalUnlock" | "GlobalUnlock" | "LocalFree" | "GlobalFree" => {
            ApiOutcome::new(1, count)
        }
        "LocalReAlloc" => ApiOutcome::new(args[0], count),

        "lstrlenA" => ApiOutcome::new(crate::kernel::memory::read_long_cstr_at(memory, arg(0)).len() as u32, count),
        "lstrlenW" => ApiOutcome::new(wide_len(memory, arg(0)), count),
        "MultiByteToWideChar" => {
            // No string, or a length of 0, is an error, not an empty
            // string: cubeb converts the device ID it was given (none
            // for the default device) and takes 0 to mean none.
            // (A 64-bit program's calls of it with plain UTF-8 that
            // fits are answered without the lock, `lockless`, #256:
            // the same conversion, `unicode::utf8_to_wide`.)
            let utf8 = args[0] == crate::win32::unicode::CP_UTF8;
            // The source and the destination whole: a 64-bit program's
            // may be above 4 GiB (#1919).
            let (source_at, destination) = (crate::win32::x64::whole_arg(ctx, args, 2), crate::win32::x64::whole_arg(ctx, args, 4));
            if source_at == 0 || args[3] == 0 {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                ApiOutcome::new(0, count)
            } else if args[1] & !0xF != 0 || (!utf8 && args[1] & 3 == 3) {
                // A flag there is not, or MB_PRECOMPOSED together with
                // MB_COMPOSITE in a code page (UTF-8 takes the four
                // flags, even those two together), as measured on
                // Windows (#826): ERROR_INVALID_FLAGS.
                ctx.shared.borrow_mut().last_error = 1004;
                ApiOutcome::new(0, count)
            } else {
                // An explicit length converts exactly that many bytes (any
                // terminator among them included); -1 converts through the
                // terminator.
                let mut source = if (args[3] as i32) < 0 {
                    crate::kernel::memory::read_long_cstr_at(memory, source_at)
                } else {
                    memory.read_bytes_at(source_at, args[3] as usize).unwrap_or_default()
                };
                if (args[3] as i32) < 0 {
                    source.push(0);
                }
                // UTF-8 (CP_UTF8) or the ANSI code page.
                let (units, valid) = if utf8 {
                    crate::win32::unicode::utf8_to_wide(&source)
                } else if let Some(table) = crate::win32::unicode::dbcs(args[0]) {
                    // A double-byte code page (#934): a lead byte
                    // and the byte after it are one character.
                    table.to_wide(&source)
                } else {
                    // (The code page asked for: Windows-1252's 0x80 is
                    // the euro, #695; 1250 and 1251 as themselves.)
                    let code_page = crate::win32::unicode::named_code_page(args[0]);
                    if args[1] & crate::win32::unicode::MB_USEGLYPHCHARS != 0 {
                        // An OEM code page's control bytes as the
                        // characters they are drawn as (#826).
                        (source.iter().map(|&byte| crate::win32::unicode::cp_glyph_unit(code_page, byte)).collect(), true)
                    } else {
                        // (Bytes that are no character of the code
                        // page, which MB_ERR_INVALID_CHARS refuses:
                        // 1253 has three, #915.)
                        let valid = !source.iter().any(|&byte| crate::win32::unicode::cp_refuses(code_page, byte));
                        (crate::win32::unicode::cp_to_wide(code_page, &source), valid)
                    }
                };
                // MB_COMPOSITE in a code page: each character Windows
                // takes apart as its letter and marks (é as e and
                // U+0301); UTF-8 takes the flag and heeds it not, as
                // measured on Windows (#838). A buffer that ends
                // among the units of the text's last character is no
                // error there: what fits is written and counted.
                let (mut units, last) = if !utf8 && args[1] & 2 != 0 { crate::win32::unicode::to_composite(&units) } else { (units, 1) };
                let capacity = args[5];
                if capacity != 0 && (capacity as usize) < units.len() && capacity as usize + last > units.len() {
                    units.truncate(capacity as usize);
                }
                let needed = units.len() as u32;
                // (In a double-byte code page a buffer that is full
                // before the bytes that are no character is too
                // small, not that error: "F mb-lone-lead-plainroom1
                // 932 8 : ret 0 error 122 : 0041 cccc" of "A" and a
                // lead byte, beside "F mb-lone-lead 932 a : !1113",
                // compose-windows.txt, #935. Not measured elsewhere.)
                let full_first = capacity != 0
                    && args[1] & 2 == 0
                    && crate::win32::unicode::dbcs(args[0]).is_some_and(|table| capacity as usize <= table.valid_before(&source));
                if !valid && args[1] & crate::win32::unicode::MB_ERR_INVALID_CHARS != 0 && !full_first {
                    ctx.shared.borrow_mut().last_error = 1113; // ERROR_NO_UNICODE_TRANSLATION
                    ApiOutcome::new(0, count)
                } else if capacity == 0 {
                    ApiOutcome::new(needed, count)
                } else if capacity < needed || destination == 0 {
                    // What fits is written all the same, with
                    // MB_COMPOSITE (#838) and without it, in UTF-8
                    // too, be it the first half of a surrogate pair:
                    // "F mb-caf-plainroom2 1252 0 : ret 0 error 122 :
                    // 0063 0061 cccc", "F mb-utf8-long-plainroom4
                    // 65001 0 : ... 0061 00e9 4e2d d83d cccc"
                    // (compose-windows.txt, windows-oracle run
                    // 50482772179; #935).
                    if destination != 0 {
                        let wide: Vec<u8> = units[..capacity as usize].iter().flat_map(|u| u.to_le_bytes()).collect();
                        let _ = memory.write_bytes_at(destination, &wide);
                    }
                    ctx.shared.borrow_mut().last_error = 122; // ERROR_INSUFFICIENT_BUFFER
                    ApiOutcome::new(0, count)
                } else {
                    let wide: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                    let _ = memory.write_bytes_at(destination, &wide);
                    ApiOutcome::new(needed, count)
                }
            }
        }
        // (The lstr*A calls' strings whole, the destination handed back
        // whole: a 64-bit program's may be above 4 GiB, #2028.)
        "lstrcpyA" => {
            let text = crate::kernel::memory::read_long_cstr_at(memory, arg(1));
            if write_cstr_at(memory, arg(0), &text).is_some() {
                ApiOutcome::new(crate::win32::x64::give_back(ctx, arg(0)), count)
            } else {
                ApiOutcome::new(0, count)
            }
        }
        "lstrcatA" => {
            let mut text = crate::kernel::memory::read_long_cstr_at(memory, arg(0));
            text.extend_from_slice(&crate::kernel::memory::read_long_cstr_at(memory, arg(1)));
            if write_cstr_at(memory, arg(0), &text).is_some() {
                ApiOutcome::new(crate::win32::x64::give_back(ctx, arg(0)), count)
            } else {
                ApiOutcome::new(0, count)
            }
        }
        "lstrcpynA" => {
            let max = args[2] as usize;
            let mut text = if arg(1) == 0 { Vec::new() } else { memory.read_bytes_at(arg(1), max.min(65536)).unwrap_or_default() };
            if let Some(end) = text.iter().position(|&byte| byte == 0) {
                text.truncate(end);
            }
            if text.len() >= max.saturating_sub(1) {
                text.truncate(max.saturating_sub(1));
            }
            if write_cstr_at(memory, arg(0), &text).is_some() {
                ApiOutcome::new(crate::win32::x64::give_back(ctx, arg(0)), count)
            } else {
                ApiOutcome::new(0, count)
            }
        }
        // CompareStringA's order (lstrcmpiA without case), -1 0 1, a
        // NULL before every string (#700).
        "lstrcmpA" | "lstrcmpiA" => {
            let flags = if name == "lstrcmpiA" { collate::nls::NORM_IGNORECASE } else { 0 };
            let read = |va: u64| unicode::ansi_to_wide(&read_cstr_at(memory, va));
            ApiOutcome::new(unicode::lstrcmp(arg(0), arg(1), read, flags), count)
        }

        "GetLocaleInfoA" => ApiOutcome::new(modern::get_locale_info(ctx, memory, args[0], args[1], arg(2), args[3], false), count),
        "GetTimeFormatA" | "GetDateFormatA" => {
            if args[5] > 0 && arg(4) != 0 {
                let _ = write_cstr_at(memory, arg(4), b"12:00");
            }
            ApiOutcome::new(5, count)
        }
        "GetLocalTime" => {
            // SYSTEMTIME is eight WORDs; Notepad only formats it on print paths.
            if arg(0) != 0 {
                let _ = memory.write_bytes_at(arg(0), &[0u8; 16]);
            }
            ApiOutcome::new(0, count)
        }

        "CreateFileA" => {
            let handle = ctx.shared.borrow_mut().stand_in("file").unwrap_or(u32::MAX);
            ApiOutcome::new(handle, count)
        }
        "_lcreat" | "_lopen" => {
            let handle = ctx.shared.borrow_mut().stand_in("file").unwrap_or(u32::MAX);
            ApiOutcome::new(handle, count)
        }
        "_lclose" | "FindClose" | "DeleteFileA" => ApiOutcome::new(0, count),
        "_lwrite" => ApiOutcome::new(args[2], count),
        "_lread" | "_llseek" => ApiOutcome::new(0, count),
        "FindFirstFileA" => {
            ctx.shared.borrow_mut().last_error = 2;
            ApiOutcome::new(u32::MAX, count)
        }
        _ => return None,
    };
    Some(outcome)
}

/// GetProcAddress's answer for `import` of the module `handle`, the last
/// error left alone: a genuine module's export (forwarders followed), else
/// a function of a DLL the subsystem provides (by name, or `#ordinal`),
/// or a thunk for a delay-loaded import a loaded module declares.
pub fn proc_address(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, import: &ImportName) -> Option<u32> {
    if let Some(address) = crate::win32::module::proc_address(ctx, memory, handle, import, 0) {
        return Some(address);
    }
    let dll = crate::win32::kernel32::process_module_name(ctx, handle)?;
    // Functions of Rust-backed DLLs by name, or "#ordinal".
    let name = match import {
        ImportName::ByName(name) => name.clone(),
        ImportName::Ordinal(ordinal) => format!("#{ordinal}"),
    };
    if !crate::win32::kernel32::exports(dll, &name) || !crate::win32::module::comctl32_exports(dll, &name, crate::win32::uxtheme::themed(ctx)) {
        return None;
    }
    let dll = crate::win32::also_exported::host(dll, &name);
    crate::win32::kernel32::dynamic_thunk(ctx, dll, &name).or_else(|| {
        crate::win32::nt::declared_delay_import(ctx, memory, dll, &name)
            .then(|| crate::win32::kernel32::import_thunk(ctx, dll, &name))
            .flatten()
    })
}

fn wide_len(memory: &mut dyn GuestMemory, va: u64) -> u32 {
    const MAX_WIDE_CHARS: u32 = 1 << 20;
    for index in 0..MAX_WIDE_CHARS {
        let Some(bytes) = memory.read_bytes_at(va.wrapping_add(u64::from(index) * 2), 2) else {
            return index;
        };
        if bytes.len() < 2 || bytes[0] == 0 && bytes[1] == 0 {
            return index;
        }
    }
    MAX_WIDE_CHARS
}

fn write_file(
    memory: &mut dyn GuestMemory,
    args: &[u32],
    (buffer, bytes_written): (u64, u64),
    count: usize,
) -> ApiOutcome {
    // (The buffer and the count's out are the program's whole pointers:
    // above 4 GiB in a 64-bit one, #2375.)
    let handle = args[0];
    let length = args[2];
    if handle == 0 || length > 16 * 1024 * 1024 {
        return ApiOutcome::new(0, count);
    }
    let Some(bytes) = memory.read_bytes_at(buffer, length as usize) else {
        return ApiOutcome::new(0, count);
    };
    {
        use std::io::Write;
        let mut stdout = std::io::stdout().lock();
        if stdout
            .write_all(&bytes)
            .and_then(|()| stdout.flush())
            .is_err()
        {
            return ApiOutcome::new(0, count);
        }
    }
    if bytes_written != 0 && memory.write_u32_at(bytes_written, length).is_none() {
        return ApiOutcome::new(0, count);
    }
    ApiOutcome::new(1, count)
}

#[cfg(test)]
#[path = "kernel32_base_high_tests.rs"]
mod high_tests;
