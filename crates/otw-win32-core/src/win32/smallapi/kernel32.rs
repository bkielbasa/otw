//! KERNEL32's small functions (#1941): A forms of W functions OTW has (and
//! W forms of A ones), queries of what OTW knows (memory, processors, the
//! firmware, the session), the app-model calls of a desktop process,
//! the unsuffixed `lstr*` exports, and SHLWAPI-free odds and ends. Where
//! the documentation leaves it open, as Windows answered `api1941.c`
//! (testdata/api1941-windows.txt):
//!
//! - The AppPolicy calls given a token (the pseudo tokens or a token
//!   handle) answer ERROR_SUCCESS with a desktop process's policy:
//!   termination ExitProcess (0), thread initialisation none (0),
//!   windowing classic desktop (2), developer diagnostics shown (1),
//!   CreateFile access full (0), Media Foundation codecs all (0), CLR
//!   compatibility classic desktop (1), lifecycle unmanaged (0); given
//!   anything else (a process handle) 0 written and
//!   HRESULT_FROM_NT(STATUS_OBJECT_TYPE_MISMATCH).
//! - GetPackageFamilyName and GetPackageFullName of an unpackaged process:
//!   APPMODEL_ERROR_NO_PACKAGE (15700); GetApplicationUserModelId
//!   APPMODEL_ERROR_NO_APPLICATION (15703); the length left alone.
//! - ConvertDefaultLocale: LOCALE_NEUTRAL and LOCALE_USER_DEFAULT the
//!   user's locale, LOCALE_SYSTEM_DEFAULT the system's, a language alone
//!   its SUBLANG_DEFAULT (Chinese: 0x804), anything else as it is.
//! - GetPhysicallyInstalledSystemMemory sets the last error to 0; NULL:
//!   ERROR_INVALID_PARAMETER.
//! - The NUMA calls know node 0 and proximity 0: another proximity is
//!   ERROR_NOT_FOUND, another node ERROR_INVALID_PARAMETER, nothing
//!   written.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{kobj, unicode, ApiContext, GuestMemory, GuestMemoryAt};

use super::{api, api_whole, forward, forward_whole, release, release_arg_at, scratch, set_error, whole, wide_arg_at};

const K32: &str = "KERNEL32.dll";
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NOT_FOUND: u32 = 1168;
const APPMODEL_ERROR_NO_PACKAGE: u32 = 15700;
const APPMODEL_ERROR_NO_APPLICATION: u32 = 15703;
/// HRESULT_FROM_NT(STATUS_OBJECT_TYPE_MISMATCH).
const NOT_A_TOKEN: u32 = 0xD000_0024;
/// FirmwareTypeUefi: OTW boots from UEFI.
const FIRMWARE_UEFI: u32 = 2;

/// A desktop process's answer to each AppPolicy call.
fn app_policy(name: &str) -> Option<u32> {
    Some(match name {
        "AppPolicyGetProcessTerminationMethod" | "AppPolicyGetThreadInitializationType" | "AppPolicyGetCreateFileAccess"
        | "AppPolicyGetMediaFoundationCodecLoading" | "AppPolicyGetLifecycleManagement" => 0,
        "AppPolicyGetShowDeveloperDiagnostic" | "AppPolicyGetClrCompat" => 1,
        "AppPolicyGetWindowingModel" => 2,
        _ => return None,
    })
}

pub fn arg_count(name: &str) -> Option<usize> {
    if app_policy(name).is_some() {
        return Some(2);
    }
    Some(match name {
        "GetMaximumProcessorGroupCount" | "WTSGetActiveConsoleSessionId" => 0,
        "GetPhysicallyInstalledSystemMemory" | "EncodeSystemPointer" | "DecodeSystemPointer" | "AddAtomW" | "FindAtomW"
        | "GetFirmwareType" | "RestoreLastError" | "ConvertDefaultLocale" | "lstrlen" => 1,
        "GetCompressedFileSizeA" | "GetTempPath2A" | "GetSystemDefaultLocaleName" | "IsProcessCritical"
        | "GetNumaProximityNode" | "GetNumaProximityNodeEx" | "GetNumaAvailableMemoryNode" | "GetNumaAvailableMemoryNodeEx"
        | "GetNumaNodeProcessorMaskEx" | "lstrcat" | "lstrcmp" | "lstrcmpi" | "lstrcpy" => 2,
        "GetFileAttributesExA" | "CreateDirectoryExA" | "CreateDirectoryExW" | "GetAtomNameW" | "GlobalGetAtomNameW"
        | "GetPackageFamilyName" | "GetPackageFullName" | "GetApplicationUserModelId" | "lstrcpyn" => 3,
        "GetFinalPathNameByHandleA" => 4,
        "CopyFileExA" | "CreateSemaphoreExA" | "GetNumberFormatEx" => 6,
        _ => return None,
    })
}

/// Whether `handle` names a token: a pseudo token
/// (GetCurrentProcessToken, GetCurrentThreadToken,
/// GetCurrentThreadEffectiveToken) or a token handle of the process's.
pub fn is_token(ctx: &ApiContext, handle: u32) -> bool {
    if matches!(handle, 0xFFFF_FFFC | 0xFFFF_FFFB | 0xFFFF_FFFA) {
        return true;
    }
    let pid = ctx.shared.borrow().pid;
    kobj::with(|k| matches!(k.get(pid, handle), Some(kobj::Object::Token { .. })))
}

/// An ANSI copy of a W function's string argument, for the A function it
/// becomes (NULL and atoms as they are; `va` whole, #2028).
fn ansi_arg(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) -> u32 {
    if va < 0x10000 {
        return va as u32;
    }
    let mut bytes = unicode::wide_to_cp(unicode::ACP, &unicode::read_wstr_at(memory, va));
    bytes.push(0);
    let made = scratch(ctx, memory, bytes.len());
    let _ = memory.write_bytes(made, &bytes);
    made
}

/// ConvertDefaultLocale's answer for `lcid`.
fn default_locale(ctx: &ApiContext, memory: &mut dyn GuestMemory, lcid: u32) -> u32 {
    match lcid {
        0 | 0x400 => api(ctx, memory,K32, "GetUserDefaultLCID", &[]),
        0x800 => api(ctx, memory,K32, "GetSystemDefaultLCID", &[]),
        // A primary language alone (not the invariant locale).
        _ if lcid & !0x3FF == 0 && lcid != 0x7F => match lcid {
            0x04 => 0x804,
            language => language | 0x400,
        },
        _ => lcid,
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    let x64 = memory.ptr_size() == 8;
    // A 64-bit program's pointers whole: above 4 GiB with a low half of 0
    // is no NULL (#2028).
    let w = |index: usize| whole(ctx, args, index);
    if let Some(value) = app_policy(name) {
        // (token, &policy)
        let token = is_token(ctx, args[0]);
        let _ = memory.write_u32_at(w(1), if token { value } else { 0 });
        return Some(if token { 0 } else { NOT_A_TOKEN });
    }
    Some(match name {
        // ── A forms of W functions ──
        // (path, level, &data) / (path, &high): WIN32_FILE_ATTRIBUTE_DATA
        // holds no text.
        "GetFileAttributesExA" | "GetCompressedFileSizeA" => {
            let path = wide_arg_at(ctx, memory, w(0), 0);
            let wide = if name == "GetFileAttributesExA" { "GetFileAttributesExW" } else { "GetCompressedFileSizeW" };
            let mut own: Vec<u64> = (0..arg_count(name)?).map(w).collect();
            own[0] = u64::from(path);
            let value = api_whole(ctx, memory, K32, wide, &own);
            release_arg_at(ctx, w(0), path);
            value
        }
        // (from, to, progress, its data, &cancel, flags)
        "CopyFileExA" => {
            let (from, to) = (wide_arg_at(ctx, memory, w(0), 0), wide_arg_at(ctx, memory, w(1), 0));
            let value = api_whole(ctx, memory, K32, "CopyFileExW", &[u64::from(from), u64::from(to), w(2), w(3), w(4), w(5)]);
            release_arg_at(ctx, w(0), from);
            release_arg_at(ctx, w(1), to);
            value
        }
        // (template, new directory, security): the template's attributes
        // are its compression and encryption, which OTW's drives lack.
        "CreateDirectoryExA" => {
            let path = wide_arg_at(ctx, memory, w(1), 0);
            let value = api_whole(ctx, memory, K32, "CreateDirectoryW", &[u64::from(path), w(2)]);
            release_arg_at(ctx, w(1), path);
            value
        }
        "CreateDirectoryExW" => forward_whole(ctx, memory, K32, "CreateDirectoryW", &[w(1), w(2)]),
        // (file, buffer, size in characters, flags)
        "GetFinalPathNameByHandleA" => {
            const ROOM: u32 = 32768;
            let buffer = scratch(ctx, memory, ROOM as usize * 2 + 2);
            // (In a scope of its own: the W call's buffer is OTW's, not
            // the program's whole one, #2066.)
            let own = [w(0), u64::from(buffer), u64::from(ROOM), u64::from(args[3])];
            let length = api_whole(ctx, memory, K32, "GetFinalPathNameByHandleW", &own);
            let units = if length == 0 || length >= ROOM { Vec::new() } else { unicode::read_wstr(memory, buffer) };
            release(ctx, buffer);
            if length == 0 {
                return Some(0);
            }
            let bytes = unicode::wide_to_cp(unicode::ACP, &units);
            if (bytes.len() as u32) < args[2] && w(1) != 0 {
                let _ = memory.write_bytes_at(w(1), &[bytes.as_slice(), &[0]].concat());
                bytes.len() as u32
            } else {
                bytes.len() as u32 + 1
            }
        }
        // (security, initial, maximum, name, flags, access)
        "CreateSemaphoreExA" => {
            let named = wide_arg_at(ctx, memory, w(3), 0);
            let own = [w(0), w(1), w(2), u64::from(named), w(4), w(5)];
            let value = api_whole(ctx, memory, K32, "CreateSemaphoreExW", &own);
            release_arg_at(ctx, w(3), named);
            value
        }
        "GetTempPath2A" => forward(ctx, memory, K32, "GetTempPathA", &args[..2]),
        "GetSystemDefaultLocaleName" => forward(ctx, memory, K32, "GetUserDefaultLocaleName", &args[..2]),
        // ── W forms of the atom functions ──
        "AddAtomW" | "FindAtomW" => {
            let text = ansi_arg(ctx, memory, w(0));
            let value = forward(ctx, memory, K32, if name == "AddAtomW" { "AddAtomA" } else { "FindAtomA" }, &[text]);
            release_arg_at(ctx, w(0), text);
            value
        }
        // (atom, buffer, size in characters)
        "GetAtomNameW" | "GlobalGetAtomNameW" => {
            let a = if name == "GetAtomNameW" { "GetAtomNameA" } else { "GlobalGetAtomNameA" };
            let room = args[2].min(0x10000);
            let buffer = scratch(ctx, memory, room as usize + 1);
            let length = forward(ctx, memory, K32, a, &[args[0], if w(1) == 0 { 0 } else { buffer }, room]);
            if length != 0 && w(1) != 0 {
                let bytes = crate::win32::read_cstr(memory, buffer);
                unicode::write_wide_at(memory, w(1), &unicode::cp_to_wide(unicode::ACP, &bytes), true);
            }
            release(ctx, buffer);
            length
        }
        // ── The unsuffixed exports: the A functions ──
        "lstrcat" | "lstrcmp" | "lstrcmpi" | "lstrcpy" | "lstrcpyn" | "lstrlen" => {
            let a = match name {
                "lstrcat" => "lstrcatA",
                "lstrcmp" => "lstrcmpA",
                "lstrcmpi" => "lstrcmpiA",
                "lstrcpy" => "lstrcpyA",
                "lstrcpyn" => "lstrcpynA",
                _ => "lstrlenA",
            };
            forward(ctx, memory, K32, a, &args[..arg_count(name)?])
        }
        // ── Queries ──
        "GetPhysicallyInstalledSystemMemory" => {
            if w(0) == 0 {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            let (total, _) = crate::platform::load::memory().unwrap_or((2 << 30, 1 << 30));
            let _ = memory.write_u64_at(w(0), total / 1024);
            set_error(ctx, 0);
            1
        }
        "GetMaximumProcessorGroupCount" => 1,
        // (proximity, &node): UCHAR, or USHORT for the Ex form.
        "GetNumaProximityNode" | "GetNumaProximityNodeEx" => {
            if args[0] != 0 {
                set_error(ctx, ERROR_NOT_FOUND);
                return Some(0);
            }
            let width = if name.ends_with("Ex") { 2 } else { 1 };
            let _ = memory.write_bytes_at(w(1), &[0; 2][..width]);
            1
        }
        // (node, &available bytes)
        "GetNumaAvailableMemoryNode" | "GetNumaAvailableMemoryNodeEx" => {
            let node = if name.ends_with("Ex") { args[0] & 0xFFFF } else { args[0] & 0xFF };
            if node != 0 {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            let (_, free) = crate::platform::load::memory().unwrap_or((2 << 30, 1 << 30));
            let _ = memory.write_u64_at(w(1), free);
            1
        }
        // (node, &GROUP_AFFINITY { KAFFINITY mask; WORD group, reserved[3] })
        "GetNumaNodeProcessorMaskEx" => {
            if args[0] & 0xFFFF != 0 {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            let processors = crate::win32::processor_count(ctx, x64);
            let mask = if processors >= 64 { u64::MAX } else { (1u64 << processors) - 1 };
            let _ = memory.write_ptr_at(w(1), mask);
            let _ = memory.write_bytes_at(w(1) + u64::from(memory.ptr_size()), &[0; 8]);
            1
        }
        "GetFirmwareType" => {
            if w(0) == 0 {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            let _ = memory.write_u32_at(w(0), FIRMWARE_UEFI);
            1
        }
        // (process, &critical): no process of a program's is critical.
        "IsProcessCritical" => {
            let _ = memory.write_u32_at(w(1), 0);
            1
        }
        // The console's session: the one every process of OTW's is in.
        "WTSGetActiveConsoleSessionId" => {
            let slot = scratch(ctx, memory, 4);
            let pid = ctx.shared.borrow().pid;
            api(ctx, memory,K32, "ProcessIdToSessionId", &[pid, slot]);
            let session = memory.read_u32(slot).unwrap_or(1);
            release(ctx, slot);
            session
        }
        // (process, &length, buffer)
        "GetPackageFamilyName" | "GetPackageFullName" => APPMODEL_ERROR_NO_PACKAGE,
        "GetApplicationUserModelId" => APPMODEL_ERROR_NO_APPLICATION,
        "ConvertDefaultLocale" => default_locale(ctx, memory, args[0]),
        // (locale name, flags, value, format, buffer, size)
        "GetNumberFormatEx" => {
            let lcid = if w(0) == 0 { 0x400 } else { api_whole(ctx, memory, K32, "LocaleNameToLCID", &[w(0), 0]) };
            if lcid == 0 {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            forward_whole(ctx, memory, K32, "GetNumberFormatW", &[u64::from(lcid), w(1), w(2), w(3), w(4), w(5)])
        }
        // ── Small ones ──
        // OTW's EncodePointer is the pointer itself: so is the system's
        // (given back whole).
        "EncodeSystemPointer" | "DecodeSystemPointer" => crate::win32::x64::give_back(ctx, w(0)),
        "RestoreLastError" => {
            set_error(ctx, args[0]);
            0
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "kernel32_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "kernel32_high_tests.rs"]
mod high_tests;
